use crate::cli::{Context, SendArgs, TextArgs};
use crate::error::{AppError, Result};
use crate::output::Emitter;
use crate::peer::Peer;
use crate::target;
use crate::util::{format_bytes, terminal_safe};
use bytes::Bytes;
use futures_util::StreamExt;
use localsend::crypto::hash::{sha256_file_content, sha256_hex};
use localsend::http::client::v2::LsHttpClientV2;
use localsend::http::dto_v2::PrepareUploadRequestDtoV2;
use localsend::http::server::v2::ServerEventV2;
use localsend::model::discovery::ProtocolType;
use localsend::model::transfer::{FileContent, FileDto, FileMetadata};
use localsend::reqwest;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

enum Source {
    Path(PathBuf),
    Memory(Bytes),
}

impl Source {
    fn into_content(self) -> FileContent {
        match self {
            Self::Path(path) => FileContent::Path(path),
            Self::Memory(bytes) => {
                let (tx, rx) = mpsc::channel(1);
                let _ = tx.try_send(bytes);
                FileContent::Stream(rx)
            }
        }
    }
}

struct Offer {
    file: FileDto,
    source: Source,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TransferKind {
    Files,
    Text,
}

struct TransferOptions<'a> {
    target: &'a str,
    pin: Option<&'a str>,
    timeout: Duration,
    kind: TransferKind,
}

pub async fn run_files(context: Context, args: SendArgs, output: Emitter) -> Result<()> {
    let cancel = CancellationToken::new();
    let signal = cancel_on_ctrl_c(cancel.clone());
    let offers = collect_files(args.paths, !args.no_checksum, &cancel, &output).await?;
    let result = run_transfer(
        context,
        args.to,
        args.pin,
        args.timeout,
        args.listen_port,
        offers,
        TransferKind::Files,
        cancel,
        output,
    )
    .await;
    signal.abort();
    result
}

pub async fn run_text(context: Context, args: TextArgs, output: Emitter) -> Result<()> {
    let text = args.text.join(" ");
    if text.is_empty() {
        return Err(AppError::input("text cannot be empty"));
    }
    let id = Uuid::new_v4().to_string();
    let bytes = Bytes::from(text.clone());
    let file = FileDto {
        id: id.clone(),
        file_name: "message.txt".to_string(),
        size: bytes.len() as u64,
        file_type: "text/plain".to_string(),
        sha256: Some(sha256_hex(&bytes)),
        preview: Some(text),
        metadata: None,
    };
    let mut offers = HashMap::new();
    offers.insert(
        id,
        Offer {
            file,
            source: Source::Memory(bytes),
        },
    );
    let cancel = CancellationToken::new();
    let signal = cancel_on_ctrl_c(cancel.clone());
    let result = run_transfer(
        context,
        args.to,
        args.pin,
        args.timeout,
        args.listen_port,
        offers,
        TransferKind::Text,
        cancel,
        output,
    )
    .await;
    signal.abort();
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_transfer(
    context: Context,
    target_value: String,
    pin: Option<String>,
    timeout: Duration,
    listen_port: u16,
    offers: HashMap<String, Offer>,
    kind: TransferKind,
    cancel: CancellationToken,
    output: Emitter,
) -> Result<()> {
    let mut peer = Peer::start(&context.config_dir, context.alias, listen_port, None).await?;
    let result = send_inner(
        &mut peer,
        TransferOptions {
            target: &target_value,
            pin: pin.as_deref(),
            timeout,
            kind,
        },
        offers,
        &cancel,
        &output,
    )
    .await;
    peer.shutdown().await;
    result
}

async fn send_inner(
    peer: &mut Peer,
    options: TransferOptions<'_>,
    mut offers: HashMap<String, Offer>,
    cancel: &CancellationToken,
    output: &Emitter,
) -> Result<()> {
    output.status(
        "resolving",
        json!({ "target": options.target }),
        format!("Resolving {}...", terminal_safe(options.target, false)),
    );
    let target = target::resolve(peer, options.target, options.timeout).await?;
    if cancel.is_cancelled() {
        return Err(AppError::Cancelled);
    }
    let channel = target
        .get_best_channel()
        .and_then(|channel| channel.http())
        .cloned()
        .ok_or_else(|| AppError::target("target has no reachable HTTP channel"))?;
    let allowed_cancel_ips = target_ip_addresses(&target).await;
    output.status(
        "target",
        json!({
            "alias": target.device.alias,
            "fingerprint": target.device.fingerprint,
            "host": channel.host,
            "port": channel.port,
            "protocol": channel.protocol.as_str(),
        }),
        format!(
            "Sending to {} at {}://{}:{}",
            terminal_safe(&target.device.alias, false),
            channel.protocol.as_str(),
            channel.host,
            channel.port
        ),
    );
    if channel.protocol == ProtocolType::Http {
        output.status(
            "warning",
            json!({ "kind": "unencryptedHttp" }),
            "warning: target uses unencrypted HTTP",
        );
    }

    let expected_fingerprint = match channel.protocol {
        ProtocolType::Https => Some(target.device.fingerprint.clone()),
        ProtocolType::Http => None,
    };
    let client = LsHttpClientV2::try_new(
        &peer.identity.key_pem,
        &peer.identity.cert_pem,
        expected_fingerprint,
        None,
    )
    .map_err(AppError::from_client)?;

    let files = offers
        .iter()
        .map(|(id, offer)| (id.clone(), offer.file.clone()))
        .collect();
    let payload = PrepareUploadRequestDtoV2 {
        info: peer.identity.register_dto(),
        files,
    };
    output.status(
        "awaitingAcceptance",
        json!({ "alias": target.device.alias, "fileCount": offers.len() }),
        format!(
            "Waiting for {} to accept...",
            terminal_safe(&target.device.alias, false)
        ),
    );
    let prepared = client
        .prepare_upload(
            channel.protocol,
            &channel.host,
            channel.port,
            None,
            payload,
            options.pin,
            cancel.clone(),
        )
        .await
        .map_err(AppError::from_client)?;

    let Some(response) = prepared.response else {
        if options.kind == TransferKind::Text {
            output.result(
                "complete",
                json!({ "kind": "text", "alias": target.device.alias }),
                format!(
                    "Text sent to {}.",
                    terminal_safe(&target.device.alias, false)
                ),
            );
            return Ok(());
        }
        return Err(AppError::Rejected("receiver accepted no files".to_string()));
    };

    let offered_count = offers.len();
    let accepted_count = response.files.len();
    let accepted_bytes: u64 = response
        .files
        .keys()
        .filter_map(|id| offers.get(id))
        .map(|offer| offer.file.size)
        .sum();
    output.status(
        "accepted",
        json!({
            "sessionId": response.session_id,
            "offeredFiles": offered_count,
            "acceptedFiles": accepted_count,
            "acceptedBytes": accepted_bytes,
        }),
        format!(
            "Accepted {accepted_count}/{offered_count} files ({})",
            format_bytes(accepted_bytes)
        ),
    );

    let mut ids: Vec<String> = response.files.keys().cloned().collect();
    ids.sort_by_key(|id| {
        offers
            .get(id)
            .map(|offer| offer.file.file_name.clone())
            .unwrap_or_default()
    });
    let started = Instant::now();
    let mut sent_files = 0usize;
    let mut sent_bytes = 0u64;

    for id in ids {
        let token = response.files.get(&id).cloned().ok_or_else(|| {
            AppError::Integrity(format!("receiver omitted token for accepted file {id}"))
        })?;
        let offer = offers.remove(&id).ok_or_else(|| {
            AppError::Integrity(format!("receiver accepted unknown file ID {id}"))
        })?;
        let file_name = offer.file.file_name.clone();
        let file_size = offer.file.size;
        output.status(
            "fileStarted",
            json!({ "fileId": id, "fileName": file_name, "size": file_size }),
            format!(
                "Uploading {} ({})",
                terminal_safe(&file_name, false),
                format_bytes(file_size)
            ),
        );

        let progress = Arc::new(AtomicU64::new(0));
        let body = upload_body(offer.source.into_content(), {
            let progress = progress.clone();
            move |bytes| progress.store(bytes, Ordering::Relaxed)
        });
        let upload = client.upload(
            channel.protocol,
            &channel.host,
            channel.port,
            None,
            &response.session_id,
            &id,
            &token,
            body,
            cancel.clone(),
        );
        tokio::pin!(upload);
        let mut tick = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(1),
            Duration::from_secs(1),
        );
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let upload_result = loop {
            tokio::select! {
                result = &mut upload => break result,
                _ = tick.tick() => {
                    let sent = progress.load(Ordering::Relaxed);
                    output.status(
                        "progress",
                        json!({ "fileId": id, "fileName": file_name, "sent": sent, "total": file_size }),
                        format!(
                            "  {}: {} / {}",
                            terminal_safe(&file_name, false),
                            format_bytes(sent),
                            format_bytes(file_size)
                        ),
                    );
                }
                event = peer.next_server_event() => {
                    match event {
                        Some(ServerEventV2::CancelReceived { ip, session_id })
                            if session_id == response.session_id
                                && allowed_cancel_ips.contains(&ip.ip) => cancel.cancel(),
                        Some(event) => peer.handle_passive_event(event).await,
                        None => {}
                    }
                }
            }
        };
        if let Err(error) = upload_result {
            let _ = client
                .cancel(
                    channel.protocol,
                    &channel.host,
                    channel.port,
                    &response.session_id,
                )
                .await;
            return Err(AppError::from_client(error));
        }
        sent_files += 1;
        sent_bytes += file_size;
        output.status(
            "fileComplete",
            json!({ "fileId": id, "fileName": file_name, "size": file_size }),
            format!("Sent {}.", terminal_safe(&file_name, false)),
        );
    }

    output.result(
        "complete",
        json!({
            "kind": if options.kind == TransferKind::Text { "text" } else { "files" },
            "alias": target.device.alias,
            "files": sent_files,
            "bytes": sent_bytes,
            "elapsedMs": started.elapsed().as_millis(),
        }),
        format!(
            "Sent {sent_files} file{} ({}) to {} in {:.1}s.",
            if sent_files == 1 { "" } else { "s" },
            format_bytes(sent_bytes),
            terminal_safe(&target.device.alias, false),
            started.elapsed().as_secs_f64()
        ),
    );

    if accepted_count != offered_count {
        return Err(AppError::Partial(format!(
            "receiver accepted {accepted_count} of {offered_count} files"
        )));
    }
    Ok(())
}

async fn collect_files(
    paths: Vec<PathBuf>,
    checksums: bool,
    cancel: &CancellationToken,
    output: &Emitter,
) -> Result<HashMap<String, Offer>> {
    let mut offers = HashMap::new();
    for path in paths {
        let metadata = tokio::fs::metadata(&path)
            .await
            .map_err(|error| AppError::input(format!("cannot read {}: {error}", path.display())))?;
        if !metadata.is_file() {
            return Err(AppError::input(format!(
                "not a regular file: {}",
                path.display()
            )));
        }
        tokio::fs::File::open(&path)
            .await
            .map_err(|error| AppError::input(format!("cannot open {}: {error}", path.display())))?;
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .ok_or_else(|| AppError::input(format!("path has no file name: {}", path.display())))?;
        let checksum = if checksums {
            output.status(
                "hashing",
                json!({ "path": path, "size": metadata.len() }),
                format!("Hashing {file_name}..."),
            );
            Some(
                sha256_file_content(FileContent::Path(path.clone()), cancel, |_| {})
                    .await
                    .map_err(|error| match error {
                        localsend::crypto::hash::HashError::Cancelled => AppError::Cancelled,
                        other => {
                            AppError::input(format!("could not hash {}: {other}", path.display()))
                        }
                    })?,
            )
        } else {
            None
        };
        let id = Uuid::new_v4().to_string();
        offers.insert(
            id.clone(),
            Offer {
                file: FileDto {
                    id,
                    file_name,
                    size: metadata.len(),
                    file_type: mime_guess::from_path(&path)
                        .first_or_octet_stream()
                        .to_string(),
                    sha256: checksum,
                    preview: None,
                    metadata: FileMetadata::from_fs_metadata(&metadata),
                },
                source: Source::Path(path),
            },
        );
    }
    Ok(offers)
}

fn upload_body(content: FileContent, progress: impl Fn(u64) + Send + 'static) -> reqwest::Body {
    let mut sent = 0u64;
    let stream = ReceiverStream::new(content.into_receiver()).map(move |chunk| {
        sent += chunk.len() as u64;
        progress(sent);
        Ok::<Bytes, anyhow::Error>(chunk)
    });
    reqwest::Body::wrap_stream(stream)
}

fn cancel_on_ctrl_c(cancel: CancellationToken) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            cancel.cancel();
        }
    })
}

async fn target_ip_addresses(target: &localsend::discovery::StatefulDevice) -> HashSet<IpAddr> {
    let mut addresses = HashSet::new();
    for channel in target
        .get_ranked_channels()
        .into_iter()
        .filter_map(|channel| channel.http())
    {
        let unscoped = channel.host.split('%').next().unwrap_or(&channel.host);
        if let Ok(address) = unscoped.parse() {
            addresses.insert(address);
            continue;
        }
        if let Ok(resolved) = tokio::net::lookup_host((channel.host.as_str(), channel.port)).await {
            addresses.extend(resolved.map(|address| address.ip()));
        }
    }
    addresses
}
