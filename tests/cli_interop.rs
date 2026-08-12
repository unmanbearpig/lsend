use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use wait_timeout::ChildExt;

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self(Some(child))
    }

    fn child(&mut self) -> &mut Child {
        self.0.as_mut().unwrap()
    }

    fn take(&mut self) -> Child {
        self.0.take().unwrap()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[test]
fn file_crosses_real_mtls_client_and_server() {
    let root = tempfile::tempdir().unwrap();
    let receive_dir = root.path().join("received");
    let receiver_config = root.path().join("receiver-config");
    let sender_config = root.path().join("sender-config");
    std::fs::create_dir_all(&receive_dir).unwrap();
    let first_dir = root.path().join("first");
    let second_dir = root.path().join("second");
    std::fs::create_dir_all(&first_dir).unwrap();
    std::fs::create_dir_all(&second_dir).unwrap();
    let first = first_dir.join("payload.txt");
    let second = second_dir.join("payload.txt");
    let expected_first = b"official-core mTLS interoperability: first\n";
    let expected_second = b"official-core mTLS interoperability: second\n";
    std::fs::write(&first, expected_first).unwrap();
    std::fs::write(&second, expected_second).unwrap();

    let mut receiver = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_lsend"))
            .env("RUST_LOG", "off")
            .args(["--alias", "Interop Receiver", "--json"])
            .arg("--config-dir")
            .arg(&receiver_config)
            .args(["receive", "--accept", "all", "--port", "0", "--once"])
            .arg("--output")
            .arg(&receive_dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stdout = receiver.child().stdout.take().unwrap();
    let mut receiver_stdout = BufReader::new(stdout);
    let port = read_ready_port(&mut receiver_stdout);

    let mut sender = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_lsend"))
            .env("RUST_LOG", "off")
            .args(["--alias", "Interop Sender", "--json"])
            .arg("--config-dir")
            .arg(&sender_config)
            .args(["send", "--to", &format!("https://127.0.0.1:{port}")])
            .arg(&first)
            .arg(&second)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let sender_status = sender
        .child()
        .wait_timeout(Duration::from_secs(45))
        .unwrap()
        .unwrap_or_else(|| {
            let _ = sender.child().kill();
            panic!("sender timed out")
        });
    let sender_output = sender.take().wait_with_output().unwrap();
    assert!(
        sender_status.success(),
        "sender failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&sender_output.stdout),
        String::from_utf8_lossy(&sender_output.stderr)
    );

    let receiver_status = receiver
        .child()
        .wait_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap_or_else(|| {
            let _ = receiver.child().kill();
            panic!("receiver timed out")
        });
    let mut receiver_tail = String::new();
    receiver_stdout.read_to_string(&mut receiver_tail).unwrap();
    assert!(
        receiver_status.success(),
        "receiver failed\nstdout tail:\n{receiver_tail}"
    );
    let _ = receiver.take().wait();

    let mut received = vec![
        std::fs::read(receive_dir.join("payload.txt")).unwrap(),
        std::fs::read(receive_dir.join("payload (1).txt")).unwrap(),
    ];
    received.sort();
    let mut expected = vec![expected_first.to_vec(), expected_second.to_vec()];
    expected.sort();
    assert_eq!(received, expected);
    assert!(receiver_tail.lines().any(|line| {
        serde_json::from_str::<Value>(line)
            .ok()
            .and_then(|value| {
                value
                    .get("event")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .as_deref()
            == Some("complete")
    }));
}

fn read_ready_port(reader: &mut impl BufRead) -> u16 {
    for _ in 0..20 {
        let mut line = String::new();
        assert_ne!(
            reader.read_line(&mut line).unwrap(),
            0,
            "receiver exited before ready"
        );
        let value: Value = serde_json::from_str(line.trim()).unwrap();
        if value.get("event").and_then(Value::as_str) == Some("ready") {
            return value.get("port").and_then(Value::as_u64).unwrap() as u16;
        }
    }
    panic!("receiver did not emit a ready event")
}
