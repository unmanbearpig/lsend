use localsend::crypto::cert::generate_self_signed;
use localsend::crypto::hash::sha256_hex;
use localsend::http::client::v2::LsHttpClientV2;
use localsend::http::dto_v2::{PrepareUploadRequestDtoV2, RegisterDtoV2};
use localsend::http::server::common::save::FileUploadTarget;
use localsend::http::server::v2::{PrepareUploadDecisionV2, ServerEventV2};
use localsend::http::server::{ServerConfigV2, TlsConfig, start_with_port};
use localsend::http::state::ClientInfo;
use localsend::model::discovery::{DeviceType, PROTOCOL_VERSION_V2, ProtocolType};
use localsend::model::transfer::FileDto;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const TIMEOUT: Duration = Duration::from_secs(45);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_sender_interoperates_with_official_core_receiver() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("from-cli.bin");
    let expected = b"lsend sender to official LocalSend core\n";
    tokio::fs::write(&input, expected).await.unwrap();

    let receiver = generate_self_signed().unwrap();
    let (event_tx, mut event_rx) = mpsc::channel(32);
    let (stop_tx, stop_rx) = oneshot::channel();
    let server = start_with_port(
        0,
        Some(TlsConfig {
            cert: receiver.certificate_pem,
            private_key: receiver.private_key_pem,
        }),
        ClientInfo {
            alias: "Official Core Receiver".to_string(),
            version: PROTOCOL_VERSION_V2.to_string(),
            device_model: Some("oracle".to_string()),
            device_type: Some(DeviceType::Desktop),
            token: receiver.fingerprint,
        },
        None,
        Some(ServerConfigV2 {
            pin: None,
            verify_checksums: true,
            event_tx,
        }),
        None,
        stop_rx,
    )
    .await
    .unwrap();

    let receiver_task = tokio::spawn(async move {
        let mut received = Vec::new();
        while let Some(event) = event_rx.recv().await {
            match event {
                ServerEventV2::Register { .. } => {}
                ServerEventV2::PrepareUpload {
                    files, decision_tx, ..
                } => {
                    let ids: HashSet<String> = files.keys().cloned().collect();
                    decision_tx
                        .send(PrepareUploadDecisionV2::Accept(ids))
                        .unwrap();
                }
                ServerEventV2::FileUpload { target_tx, .. } => {
                    let (binary_tx, mut binary_rx) = mpsc::channel(16);
                    let (result_tx, result_rx) = oneshot::channel();
                    target_tx
                        .send(FileUploadTarget::Stream {
                            binary_tx,
                            result_rx,
                        })
                        .unwrap();
                    while let Some(chunk) = binary_rx.recv().await {
                        received.extend_from_slice(&chunk);
                    }
                    result_tx.send(Ok(())).unwrap();
                }
                ServerEventV2::SessionEnd { .. } => return received,
                ServerEventV2::PrepareUploadAborted { .. }
                | ServerEventV2::CancelReceived { .. } => {}
            }
        }
        received
    });

    let output = tokio::time::timeout(
        TIMEOUT,
        Command::new(env!("CARGO_BIN_EXE_lsend"))
            .kill_on_drop(true)
            .env("RUST_LOG", "off")
            .args(["--alias", "CLI Sender", "--json"])
            .arg("--config-dir")
            .arg(root.path().join("sender-config"))
            .args([
                "send",
                "--to",
                &format!("https://127.0.0.1:{}", server.port()),
            ])
            .arg(&input)
            .output(),
    )
    .await
    .expect("CLI sender timed out")
    .unwrap();

    assert!(
        output.status.success(),
        "CLI sender failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let received = tokio::time::timeout(TIMEOUT, receiver_task)
        .await
        .expect("official receiver timed out")
        .unwrap();
    assert_eq!(received, expected);

    let _ = stop_tx.send(());
    server.wait_stopped().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn official_core_sender_interoperates_with_cli_receiver() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("received");
    tokio::fs::create_dir_all(&output_dir).await.unwrap();

    let mut receiver = Command::new(env!("CARGO_BIN_EXE_lsend"))
        .kill_on_drop(true)
        .env("RUST_LOG", "off")
        .args(["--alias", "CLI Receiver", "--json"])
        .arg("--config-dir")
        .arg(root.path().join("receiver-config"))
        .args(["receive", "--accept", "all", "--port", "0", "--once"])
        .arg("--output")
        .arg(&output_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = receiver.stdout.take().unwrap();
    let mut stdout = BufReader::new(stdout).lines();
    let ready = tokio::time::timeout(TIMEOUT, stdout.next_line())
        .await
        .expect("CLI receiver did not become ready")
        .unwrap()
        .expect("CLI receiver exited before ready");
    let ready: Value = serde_json::from_str(&ready).unwrap();
    assert_eq!(ready["event"], "ready");
    let port = ready["port"].as_u64().unwrap() as u16;
    let fingerprint = ready["fingerprint"].as_str().unwrap().to_string();

    let sender = generate_self_signed().unwrap();
    let client = LsHttpClientV2::try_new(
        &sender.private_key_pem,
        &sender.certificate_pem,
        Some(fingerprint),
        None,
    )
    .unwrap();
    let bytes = b"official LocalSend core sender to lsend receiver\n";
    let file_id = Uuid::new_v4().to_string();
    let mut files = HashMap::new();
    files.insert(
        file_id.clone(),
        FileDto {
            id: file_id.clone(),
            file_name: "from-official-core.txt".to_string(),
            size: bytes.len() as u64,
            file_type: "application/octet-stream".to_string(),
            sha256: Some(sha256_hex(bytes)),
            preview: None,
            metadata: None,
        },
    );
    let prepared = client
        .prepare_upload(
            ProtocolType::Https,
            "127.0.0.1",
            port,
            None,
            PrepareUploadRequestDtoV2 {
                info: RegisterDtoV2 {
                    alias: "Official Core Sender".to_string(),
                    version: PROTOCOL_VERSION_V2.to_string(),
                    device_model: Some("oracle".to_string()),
                    device_type: Some(DeviceType::Desktop),
                    fingerprint: sender.fingerprint,
                    port: 53317,
                    protocol: ProtocolType::Https,
                    download: false,
                },
                files,
            },
            None,
            CancellationToken::new(),
        )
        .await
        .unwrap()
        .response
        .unwrap();
    client
        .upload(
            ProtocolType::Https,
            "127.0.0.1",
            port,
            None,
            &prepared.session_id,
            &file_id,
            prepared.files.get(&file_id).unwrap(),
            localsend::reqwest::Body::from(bytes.to_vec()),
            CancellationToken::new(),
        )
        .await
        .unwrap();

    let status = tokio::time::timeout(TIMEOUT, receiver.wait())
        .await
        .expect("CLI receiver did not exit")
        .unwrap();
    let mut stdout_tail = String::new();
    while let Some(line) = stdout.next_line().await.unwrap() {
        stdout_tail.push_str(&line);
        stdout_tail.push('\n');
    }
    let mut stderr = String::new();
    receiver
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .await
        .unwrap();
    assert!(
        status.success(),
        "CLI receiver failed\nstdout:\n{stdout_tail}\nstderr:\n{stderr}"
    );
    assert_eq!(
        tokio::fs::read(output_dir.join("from-official-core.txt"))
            .await
            .unwrap(),
        bytes
    );
}
