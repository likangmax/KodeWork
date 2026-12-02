#![forbid(unsafe_code)]

use crate::AppState;
use kodework_domain::HostId;
use kodework_ssh::host_key::{HostKeyDecision, HostKeyRequest};
use tauri::State;

/// Pending host-key decisions for the renderer to display.
#[tauri::command]
pub(crate) fn pending_host_key_requests(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Vec<HostKeyRequest> {
    state.host_key.pending_for_owner(host_id)
}

/// User decision for a pending host-key request.
#[tauri::command]
pub(crate) fn answer_host_key(
    state: State<'_, AppState>,
    host_id: HostId,
    request_id: u64,
    decision: String,
) -> bool {
    let decision = match decision.as_str() {
        "trust_once" => HostKeyDecision::TrustOnce,
        "trust_and_save" => HostKeyDecision::TrustAndSave,
        _ => HostKeyDecision::Reject,
    };
    state
        .host_key
        .answer_for_owner(host_id, request_id, decision)
}

#[tauri::command]
pub(crate) fn pending_keyboard_interactive_requests(
    state: State<'_, AppState>,
    host_id: HostId,
) -> Result<Vec<kodework_ssh::keyboard_interactive::KeyboardInteractiveRequest>, String> {
    Ok(state.keyboard_interactive.pending_for_owner(host_id))
}

#[tauri::command]
pub(crate) fn answer_keyboard_interactive(
    state: State<'_, AppState>,
    host_id: HostId,
    request_id: u64,
    responses: Vec<String>,
) -> Result<bool, String> {
    // IPC may contain a password or OTP even when rejected by these size
    // bounds. Zeroizing owns it until the broker accepts ownership.
    let mut responses = zeroize::Zeroizing::new(responses);
    if responses.len() > 32 || responses.iter().any(|response| response.len() > 4096) {
        return Err("keyboard-interactive response is too large".into());
    }
    Ok(state.keyboard_interactive.answer_for_owner(
        host_id,
        request_id,
        std::mem::take(&mut *responses),
    ))
}
