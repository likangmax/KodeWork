#![forbid(unsafe_code)]

use crate::AppState;
use kodework_domain::HostId;
use tauri::State;

#[derive(serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ClipboardPasteResult {
    Text { text: String },
    Assets { remote_paths: Vec<String> },
    Empty,
}

/// Lists a remote directory over SFTP.
#[tauri::command]
pub(crate) async fn sftp_list(
    state: State<'_, AppState>,
    host_id: HostId,
    path: String,
) -> Result<Vec<kodework_sftp::backend::RemoteFileMeta>, String> {
    state.sessions.sftp_list(host_id, &path).await
}

/// Enqueues an upload through the transfer manager.
#[tauri::command]
pub(crate) async fn sftp_upload(
    state: State<'_, AppState>,
    host_id: HostId,
    local_path: String,
    remote_path: String,
    resume: bool,
) -> Result<kodework_domain::TransferId, String> {
    state
        .sessions
        .sftp_upload(host_id, &local_path, &remote_path, resume)
        .await
}

/// Reads the native system clipboard. Images and PDFs are staged via
/// the existing atomic SFTP transfer manager, and their remote paths are
/// returned only after every upload completes successfully.
#[tauri::command]
pub(crate) async fn clipboard_paste(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<ClipboardPasteResult, String> {
    use kodework_platform::clipboard::{read_clipboard, ClipboardPayload};
    use std::path::Path;

    let temp_root = crate::data_directory()
        .ok_or_else(|| "应用数据目录不可用".to_string())?
        .join("clipboard");
    let payload = tauri::async_runtime::spawn_blocking(move || read_clipboard(&temp_root))
        .await
        .map_err(|error| format!("读取剪贴板任务失败：{error}"))??;
    match payload {
        ClipboardPayload::Text(text) => Ok(ClipboardPasteResult::Text { text }),
        ClipboardPayload::Empty => Ok(ClipboardPasteResult::Empty),
        ClipboardPayload::Assets(assets) => {
            let temporary_paths = assets
                .iter()
                .filter(|asset| asset.temporary)
                .map(|asset| asset.path.clone())
                .collect::<Vec<_>>();
            let mut remote_paths = Vec::with_capacity(assets.len());
            let upload_result = async {
                for asset in assets {
                    let transfer_id = kodework_domain::TransferId::new();
                    let remote_path = format!(
                        "/tmp/kodework-paste-{}.{}",
                        transfer_id.as_uuid(),
                        asset.extension
                    );
                    state
                        .sessions
                        .sftp_upload_and_wait(
                            host_id,
                            asset.path.to_string_lossy().as_ref(),
                            &remote_path,
                        )
                        .await?;
                    remote_paths.push(remote_path);
                }
                Ok::<(), String>(())
            }
            .await;
            for path in temporary_paths {
                if Path::new(&path).is_file() {
                    let _ = std::fs::remove_file(path);
                }
            }
            upload_result?;
            Ok(ClipboardPasteResult::Assets { remote_paths })
        }
    }
}

#[tauri::command]
pub(crate) async fn clipboard_copy_text(text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || kodework_platform::clipboard::write_text(&text))
        .await
        .map_err(|error| format!("写入剪贴板任务失败：{error}"))?
}

/// Enqueues a download through the transfer manager.
#[tauri::command]
pub(crate) async fn sftp_download(
    state: State<'_, AppState>,
    host_id: HostId,
    remote_path: String,
    local_path: String,
    resume: bool,
) -> Result<kodework_domain::TransferId, String> {
    state
        .sessions
        .sftp_download(host_id, &remote_path, &local_path, resume)
        .await
}

#[tauri::command]
pub(crate) fn sftp_pause(
    state: State<'_, AppState>,
    host_id: HostId,
    transfer_id: kodework_domain::TransferId,
) -> Result<(), String> {
    state.sessions.sftp_pause(host_id, transfer_id)
}

#[tauri::command]
pub(crate) fn sftp_resume(
    state: State<'_, AppState>,
    host_id: HostId,
    transfer_id: kodework_domain::TransferId,
) -> Result<(), String> {
    state.sessions.sftp_resume(host_id, transfer_id)
}

#[tauri::command]
pub(crate) fn sftp_cancel(
    state: State<'_, AppState>,
    host_id: HostId,
    transfer_id: kodework_domain::TransferId,
) -> Result<(), String> {
    state.sessions.sftp_cancel(host_id, transfer_id)
}

/// Streams transfer events to the renderer. The manager is created on
/// first use so the subscription always has a live pump.
#[tauri::command]
pub(crate) async fn sftp_subscribe(
    state: State<'_, AppState>,
    host_id: HostId,
    on_event: tauri::ipc::Channel<kodework_sftp::manager::TransferEvent>,
) -> Result<(), String> {
    state.sessions.sftp_manager(host_id).await?;
    let Some(mut rx) = state.sessions.subscribe_transfers(host_id) else {
        return Err("no transfer manager for host".to_string());
    };
    tauri::async_runtime::spawn(async move {
        while let Some(event) = rx.recv().await {
            if on_event.send(event).is_err() {
                break;
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn sftp_dropped_events(state: State<'_, AppState>, host_id: HostId) -> u64 {
    state.sessions.transfer_dropped_events(host_id)
}
