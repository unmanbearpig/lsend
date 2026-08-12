use crate::cli::{AcceptPolicy, CollisionPolicy, Context, ReceiveArgs};
use crate::error::{AppError, Result};
use crate::output::Emitter;
use crate::peer::Peer;
use crate::util::{collision_name, format_bytes, sanitized_name, terminal_safe};
use localsend::crypto::hash::sha256_file_content;
use localsend::http::server::common::save::FileUploadTarget;
use localsend::http::server::v2::{PrepareUploadDecisionV2, ServerEventV2, SessionEndReasonV2};
use localsend::model::transfer::{FileContent, FileDto, FileMetadata};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tempfile::TempPath;
use tokio::io::AsyncWriteExt;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

struct ActiveSession {
    id: String,
    alias: String,
    files: HashMap<String, FileDto>,
    pending_files: usize,
    succeeded_files: usize,
    failed_files: usize,
    received_bytes: u64,
    ended: Option<SessionEndReasonV2>,
    started: Instant,
}

impl ActiveSession {
    fn new(id: String, alias: String, files: HashMap<String, FileDto>) -> Self {
        Self {
            id,
            alias,
            files,
            pending_files: 0,
            succeeded_files: 0,
            failed_files: 0,
            received_bytes: 0,
            ended: None,
            started: Instant::now(),
        }
    }
}

struct FileFinished {
    session_id: String,
    file_id: String,
    result: std::result::Result<PathBuf, String>,
}

struct SessionOutcome {
    failed: usize,
    cancelled: bool,
}

pub async fn run(context: Context, args: ReceiveArgs, output: Emitter) -> Result<()> {
    if args.accept == AcceptPolicy::Prompt {
        if output.is_json() {
            return Err(AppError::input(
                "--json receive requires an explicit non-interactive --accept policy",
            ));
        }
        if !std::io::stdin().is_terminal() {
            return Err(AppError::input(
                "--accept prompt requires a terminal; use --accept all explicitly",
            ));
        }
    }

    let output_dir = args
        .output
        .clone()
        .or_else(dirs::download_dir)
        .unwrap_or(std::env::current_dir()?);
    tokio::fs::create_dir_all(&output_dir)
        .await
        .map_err(|error| {
            AppError::input(format!(
                "cannot create output directory {}: {error}",
                output_dir.display()
            ))
        })?;
    let output_dir = tokio::fs::canonicalize(&output_dir)
        .await
        .map_err(|error| {
            AppError::input(format!(
                "cannot resolve output directory {}: {error}",
                output_dir.display()
            ))
        })?;

    let peer = Peer::start(
        &context.config_dir,
        context.alias,
        args.port,
        args.pin.clone(),
    )
    .await?;
    receive_loop(peer, output_dir, args, &output).await
}

async fn receive_loop(
    mut peer: Peer,
    output_dir: PathBuf,
    args: ReceiveArgs,
    output: &Emitter,
) -> Result<()> {
    if let Some(error) = peer.multicast_error() {
        output.status(
            "warning",
            json!({ "kind": "multicastUnavailable", "message": error }),
            format!("warning: multicast unavailable: {error}"),
        );
    }
    output.result(
        "ready",
        json!({
            "alias": peer.identity.alias,
            "port": peer.server.port(),
            "protocol": "https",
            "fingerprint": peer.identity.fingerprint,
            "output": output_dir,
            "accept": format!("{:?}", args.accept).to_ascii_lowercase(),
        }),
        format!(
            "Ready as {} on HTTPS port {}. Saving to {}",
            peer.identity.alias,
            peer.server.port(),
            output_dir.display()
        ),
    );

    let (finished_tx, mut finished_rx) = mpsc::channel::<FileFinished>(64);
    let mut active: Option<ActiveSession> = None;
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    let mut terminal_error: Option<AppError> = None;

    'running: loop {
        tokio::select! {
            _ = &mut signal => {
                if let Some(session) = &active {
                    peer.server.cancel_v2_session(&session.id).await;
                }
                output.status("stopping", json!({}), "Stopping receiver...");
                break;
            }
            event = peer.next_server_event() => {
                let Some(event) = event else {
                    terminal_error = Some(AppError::Network("HTTPS server event stream closed".to_string()));
                    break;
                };
                match event {
                    ServerEventV2::Register { ip, info } => {
                        peer.add_registered(ip.to_string(), info).await;
                    }
                    ServerEventV2::PrepareUpload {
                        session_id,
                        info,
                        files,
                        decision_tx,
                        ..
                    } => {
                        let message = message_of(&files).map(str::to_string);
                        let accepted = match args.accept {
                            AcceptPolicy::All => true,
                            AcceptPolicy::Prompt => {
                                let prompt = prompt_request(&info.alias, &files, message.as_deref());
                                tokio::pin!(prompt);
                                tokio::select! {
                                    result = &mut prompt => match result {
                                        Ok(accepted) => accepted,
                                        Err(error) => {
                                            let _ = decision_tx.send(PrepareUploadDecisionV2::Decline);
                                            terminal_error = Some(error);
                                            break 'running;
                                        }
                                    },
                                    _ = &mut signal => {
                                        let _ = decision_tx.send(PrepareUploadDecisionV2::Decline);
                                        output.status("stopping", json!({}), "Stopping receiver...");
                                        break 'running;
                                    }
                                }
                            }
                        };
                        if !accepted {
                            let _ = decision_tx.send(PrepareUploadDecisionV2::Decline);
                            output.status(
                                "declined",
                                json!({ "sessionId": session_id, "alias": info.alias }),
                                format!("Declined request from {}.", terminal_safe(&info.alias, false)),
                            );
                            continue;
                        }

                        if let Some(message) = message {
                            let _ = decision_tx.send(PrepareUploadDecisionV2::Accept(HashSet::new()));
                            output.result(
                                "message",
                                json!({ "sessionId": session_id, "alias": info.alias, "text": message }),
                                format!(
                                    "{}: {}",
                                    terminal_safe(&info.alias, false),
                                    terminal_safe(&message, true)
                                ),
                            );
                            if args.once {
                                break 'running;
                            }
                            continue;
                        }

                        let ids: HashSet<String> = files.keys().cloned().collect();
                        if decision_tx
                            .send(PrepareUploadDecisionV2::Accept(ids))
                            .is_err()
                        {
                            output.status(
                                "aborted",
                                json!({ "sessionId": session_id, "alias": info.alias }),
                                format!("Request from {} ended before acceptance.", terminal_safe(&info.alias, false)),
                            );
                            continue;
                        }
                        let total: u64 = files.values().map(|file| file.size).sum();
                        output.status(
                            "accepted",
                            json!({
                                "sessionId": session_id,
                                "alias": info.alias,
                                "files": files.len(),
                                "bytes": total,
                            }),
                            format!(
                                "Accepted {} file{} ({}) from {}.",
                                files.len(),
                                if files.len() == 1 { "" } else { "s" },
                                format_bytes(total),
                                terminal_safe(&info.alias, false)
                            ),
                        );
                        active = Some(ActiveSession::new(session_id, info.alias, files));
                    }
                    ServerEventV2::FileUpload {
                        session_id,
                        file_id,
                        file,
                        target_tx,
                    } => {
                        let Some(session) = active.as_mut().filter(|session| session.id == session_id) else {
                            continue;
                        };
                        let temp = match tempfile::Builder::new()
                            .prefix(".lsend-")
                            .suffix(".part")
                            .tempfile_in(&output_dir)
                        {
                            Ok(file) => file.into_temp_path(),
                            Err(error) => {
                                terminal_error = Some(AppError::Internal(error.into()));
                                break 'running;
                            }
                        };
                        let final_name = sanitized_name(&file.file_name);
                        let (binary_tx, binary_rx) = mpsc::channel(16);
                        let (result_tx, result_rx) = oneshot::channel();
                        if target_tx.send(FileUploadTarget::Stream {
                            binary_tx,
                            result_rx,
                        }).is_err() {
                            continue;
                        }
                        session.pending_files += 1;
                        output.status(
                            "fileStarted",
                            json!({
                                "sessionId": session_id,
                                "fileId": file_id,
                                "fileName": file.file_name,
                                "safeName": final_name,
                                "size": file.size,
                            }),
                            format!(
                                "Receiving {} ({})...",
                                terminal_safe(&final_name, false),
                                format_bytes(file.size)
                            ),
                        );
                        let finished_tx = finished_tx.clone();
                        let output_dir = output_dir.clone();
                        let collision = args.collision;
                        tokio::spawn(async move {
                            let result = receive_file(
                                binary_rx,
                                temp,
                                output_dir,
                                final_name,
                                collision,
                                &file,
                            )
                            .await;
                            let protocol_result = result
                                .as_ref()
                                .map(|_| ())
                                .map_err(ToString::to_string);
                            let _ = result_tx.send(protocol_result);
                            let _ = finished_tx.send(FileFinished { session_id, file_id, result }).await;
                        });
                    }
                    ServerEventV2::SessionEnd { session_id, reason } => {
                        if let Some(session) = active.as_mut().filter(|session| session.id == session_id) {
                            session.ended = Some(reason);
                        }
                    }
                    ServerEventV2::PrepareUploadAborted { session_id } => {
                        output.status(
                            "aborted",
                            json!({ "sessionId": session_id }),
                            "Sender aborted the pending request.",
                        );
                    }
                    ServerEventV2::CancelReceived { .. } => {}
                }
            }
            finished = finished_rx.recv() => {
                let Some(finished) = finished else { continue; };
                let Some(session) = active.as_mut().filter(|session| session.id == finished.session_id) else {
                    continue;
                };
                session.pending_files = session.pending_files.saturating_sub(1);
                let file = session.files.get(&finished.file_id);
                let size = file.map(|file| file.size).unwrap_or(0);
                let original_name = file
                    .map(|file| file.file_name.clone())
                    .unwrap_or_else(|| finished.file_id.clone());
                match finished.result {
                    Ok(path) => {
                        session.succeeded_files += 1;
                        session.received_bytes += size;
                        output.result(
                            "fileComplete",
                            json!({
                                "sessionId": session.id,
                                "fileId": finished.file_id,
                                "fileName": original_name,
                                "path": path,
                                "size": size,
                            }),
                            format!("Received {}", path.display()),
                        );
                    }
                    Err(error) => {
                        session.failed_files += 1;
                        output.status(
                            "fileFailed",
                            json!({
                                "sessionId": session.id,
                                "fileId": finished.file_id,
                                "fileName": original_name,
                                "message": error,
                            }),
                            format!("Failed to receive {}: {error}", terminal_safe(&original_name, false)),
                        );
                    }
                }
            }
        }

        if let Some(outcome) = finish_session_if_ready(&mut active, output)
            && args.once
        {
            if outcome.failed > 0 || outcome.cancelled {
                terminal_error = Some(AppError::Partial(format!(
                    "receive session ended with {} failed file{}{}",
                    outcome.failed,
                    if outcome.failed == 1 { "" } else { "s" },
                    if outcome.cancelled {
                        " and was cancelled"
                    } else {
                        ""
                    }
                )));
            }
            break;
        }
    }

    peer.shutdown().await;
    match terminal_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn finish_session_if_ready(
    active: &mut Option<ActiveSession>,
    output: &Emitter,
) -> Option<SessionOutcome> {
    let ready = active
        .as_ref()
        .is_some_and(|session| session.ended.is_some() && session.pending_files == 0);
    if !ready {
        return None;
    }
    let session = active.take().unwrap();
    let cancelled = session.ended == Some(SessionEndReasonV2::Cancelled);
    output.result(
        if cancelled { "cancelled" } else { "complete" },
        json!({
            "sessionId": session.id,
            "alias": session.alias,
            "files": session.succeeded_files,
            "failedFiles": session.failed_files,
            "bytes": session.received_bytes,
            "cancelled": cancelled,
            "elapsedMs": session.started.elapsed().as_millis(),
        }),
        format!(
            "{} {} file{} ({}) from {} in {:.1}s{}.",
            if cancelled {
                "Received before cancellation:"
            } else {
                "Received"
            },
            session.succeeded_files,
            if session.succeeded_files == 1 {
                ""
            } else {
                "s"
            },
            format_bytes(session.received_bytes),
            terminal_safe(&session.alias, false),
            session.started.elapsed().as_secs_f64(),
            if session.failed_files > 0 {
                format!(", {} failed", session.failed_files)
            } else {
                String::new()
            }
        ),
    );
    Some(SessionOutcome {
        failed: session.failed_files,
        cancelled,
    })
}

fn message_of(files: &HashMap<String, FileDto>) -> Option<&str> {
    if files.len() != 1 {
        return None;
    }
    let file = files.values().next()?;
    if file.file_type != "text" && !file.file_type.starts_with("text/") {
        return None;
    }
    file.preview.as_deref()
}

async fn prompt_request(
    alias: &str,
    files: &HashMap<String, FileDto>,
    message: Option<&str>,
) -> Result<bool> {
    let alias = terminal_safe(alias, false);
    let prompt = if let Some(message) = message {
        format!(
            "Incoming text from {alias}:\n{}\nAccept? [y/N] ",
            terminal_safe(message, true)
        )
    } else {
        let total: u64 = files.values().map(|file| file.size).sum();
        let mut sorted: Vec<&FileDto> = files.values().collect();
        sorted.sort_by_key(|file| std::cmp::Reverse(file.size));
        let mut text = format!(
            "Incoming transfer from {alias}: {} file{} ({})\n",
            files.len(),
            if files.len() == 1 { "" } else { "s" },
            format_bytes(total)
        );
        for file in sorted.iter().take(20) {
            text.push_str(&format!(
                "  {} ({})\n",
                terminal_safe(&file.file_name, false),
                format_bytes(file.size)
            ));
        }
        if sorted.len() > 20 {
            text.push_str(&format!("  ... and {} more\n", sorted.len() - 20));
        }
        text.push_str("Accept? [y/N] ");
        text
    };
    let (answer_tx, answer_rx) = oneshot::channel();
    std::thread::spawn(move || {
        eprint!("{prompt}");
        if let Err(error) = std::io::stderr().flush() {
            let _ = answer_tx.send(Err(error));
            return;
        }
        let mut answer = String::new();
        let result = std::io::stdin()
            .read_line(&mut answer)
            .map(|_| matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes"));
        let _ = answer_tx.send(result);
    });
    answer_rx
        .await
        .map_err(|_| AppError::Internal(anyhow::anyhow!("prompt input thread ended")))?
        .map_err(AppError::from)
}

async fn persist_temp(
    temp: TempPath,
    output_dir: PathBuf,
    name: String,
    policy: CollisionPolicy,
) -> std::result::Result<PathBuf, String> {
    tokio::task::spawn_blocking(move || persist_temp_sync(temp, &output_dir, &name, policy))
        .await
        .map_err(|error| format!("file publication task failed: {error}"))?
}

async fn receive_file(
    mut binary_rx: mpsc::Receiver<bytes::Bytes>,
    temp: TempPath,
    output_dir: PathBuf,
    name: String,
    policy: CollisionPolicy,
    metadata: &FileDto,
) -> std::result::Result<PathBuf, String> {
    let path = temp.to_path_buf();
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&path)
        .await
        .map_err(|error| format!("could not open temporary file: {error}"))?;
    let mut received = 0u64;
    while let Some(chunk) = binary_rx.recv().await {
        received = received
            .checked_add(chunk.len() as u64)
            .ok_or_else(|| "received size overflow".to_string())?;
        if received > metadata.size {
            return Err(format!(
                "size mismatch: expected {} bytes, received more than declared",
                metadata.size
            ));
        }
        file.write_all(&chunk)
            .await
            .map_err(|error| format!("could not write temporary file: {error}"))?;
    }
    file.flush()
        .await
        .map_err(|error| format!("could not flush temporary file: {error}"))?;
    drop(file);

    if received != metadata.size {
        return Err(format!(
            "size mismatch: expected {} bytes, received {received}",
            metadata.size
        ));
    }
    if let Some(expected) = &metadata.sha256 {
        let verification_cancel = CancellationToken::new();
        let actual = sha256_file_content(
            FileContent::Path(path.clone()),
            &verification_cancel,
            |_| {},
        )
        .await
        .map_err(|error| format!("could not verify checksum: {error}"))?;
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!(
                "checksum mismatch: expected {expected}, calculated {actual}"
            ));
        }
    }
    if let Some(timestamps) = metadata.metadata.clone() {
        apply_timestamps(path.clone(), timestamps).await?;
    }
    persist_temp(temp, output_dir, name, policy).await
}

async fn apply_timestamps(
    path: PathBuf,
    metadata: FileMetadata,
) -> std::result::Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let mut times = std::fs::FileTimes::new();
        let mut has_time = false;
        if let Some(modified) = metadata.modified_time() {
            times = times.set_modified(modified);
            has_time = true;
        }
        if let Some(accessed) = metadata.accessed_time() {
            times = times.set_accessed(accessed);
            has_time = true;
        }
        if has_time {
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(|error| {
                    format!("could not open temporary file for timestamps: {error}")
                })?;
            file.set_times(times)
                .map_err(|error| format!("could not apply file timestamps: {error}"))?;
        }
        Ok(())
    })
    .await
    .map_err(|error| format!("timestamp task failed: {error}"))?
}

fn persist_temp_sync(
    temp: TempPath,
    output_dir: &Path,
    name: &str,
    policy: CollisionPolicy,
) -> std::result::Result<PathBuf, String> {
    match policy {
        CollisionPolicy::Overwrite => {
            let destination = collision_name(output_dir, name, 0);
            temp.persist(&destination).map_err(|error| {
                format!(
                    "could not publish {}: {}",
                    destination.display(),
                    error.error
                )
            })?;
            Ok(destination)
        }
        CollisionPolicy::Reject => {
            let destination = collision_name(output_dir, name, 0);
            std::fs::hard_link(&temp, &destination).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    format!("destination already exists: {}", destination.display())
                } else {
                    format!("could not publish {}: {}", destination.display(), error)
                }
            })?;
            drop(temp);
            Ok(destination)
        }
        CollisionPolicy::Rename => {
            for index in 0..u32::MAX as usize {
                let destination = collision_name(output_dir, name, index);
                match std::fs::hard_link(&temp, &destination) {
                    Ok(()) => {
                        drop(temp);
                        return Ok(destination);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => {
                        return Err(format!(
                            "could not publish {}: {}",
                            destination.display(),
                            error
                        ));
                    }
                }
            }
            Err(format!(
                "could not choose a free destination name for {name}"
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use localsend::crypto::hash::sha256_hex;

    #[test]
    fn rename_policy_never_clobbers() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("report.txt"), b"old").unwrap();
        let temp = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        std::fs::write(&temp, b"new").unwrap();
        let path =
            persist_temp_sync(temp, dir.path(), "report.txt", CollisionPolicy::Rename).unwrap();
        assert_eq!(path.file_name().unwrap(), "report (1).txt");
        assert_eq!(
            std::fs::read(dir.path().join("report.txt")).unwrap(),
            b"old"
        );
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }

    #[test]
    fn reject_policy_preserves_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("report.txt"), b"old").unwrap();
        let temp = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        std::fs::write(&temp, b"new").unwrap();
        let error =
            persist_temp_sync(temp, dir.path(), "report.txt", CollisionPolicy::Reject).unwrap_err();
        assert!(error.contains("already exists"));
        assert_eq!(
            std::fs::read(dir.path().join("report.txt")).unwrap(),
            b"old"
        );
    }

    #[tokio::test]
    async fn streamed_receive_validates_then_publishes() {
        let dir = tempfile::tempdir().unwrap();
        let temp = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        let bytes = bytes::Bytes::from_static(b"verified bytes");
        let (tx, rx) = mpsc::channel(1);
        tx.send(bytes.clone()).await.unwrap();
        drop(tx);
        let metadata = FileDto {
            id: "file".to_string(),
            file_name: "verified.txt".to_string(),
            size: bytes.len() as u64,
            file_type: "text/plain".to_string(),
            sha256: Some(sha256_hex(&bytes)),
            preview: None,
            metadata: None,
        };

        let path = receive_file(
            rx,
            temp,
            dir.path().to_path_buf(),
            "verified.txt".to_string(),
            CollisionPolicy::Rename,
            &metadata,
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[tokio::test]
    async fn bad_checksum_is_never_published() {
        let dir = tempfile::tempdir().unwrap();
        let temp = tempfile::NamedTempFile::new_in(dir.path())
            .unwrap()
            .into_temp_path();
        let (tx, rx) = mpsc::channel(1);
        tx.send(bytes::Bytes::from_static(b"actual")).await.unwrap();
        drop(tx);
        let metadata = FileDto {
            id: "file".to_string(),
            file_name: "bad.txt".to_string(),
            size: 6,
            file_type: "application/octet-stream".to_string(),
            sha256: Some(sha256_hex(b"different")),
            preview: None,
            metadata: None,
        };

        let error = receive_file(
            rx,
            temp,
            dir.path().to_path_buf(),
            "bad.txt".to_string(),
            CollisionPolicy::Rename,
            &metadata,
        )
        .await
        .unwrap_err();
        assert!(error.contains("checksum mismatch"));
        assert!(!dir.path().join("bad.txt").exists());
    }
}
