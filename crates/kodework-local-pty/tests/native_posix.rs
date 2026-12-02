#![cfg(unix)]

use kodework_local_pty::{
    LocalPtyError, LocalTerminalEvent, LocalTerminalKind, LocalTerminalManager,
};
use std::time::Duration;

#[tokio::test(flavor = "current_thread")]
async fn posix_shell_round_trip_resize_exit_and_close() -> Result<(), String> {
    let capabilities = LocalTerminalManager::capabilities();
    assert!(
        capabilities.posix_shell,
        "/bin/sh is required on native CI runners"
    );
    assert!(!capabilities.powershell);
    assert!(!capabilities.command_prompt);
    assert!(!capabilities.wsl);
    let manager = LocalTerminalManager::new();
    let descriptor = manager
        .open(LocalTerminalKind::PosixShell, None, 80, 24)
        .map_err(|error| error.to_string())?;
    let result = async {
        let mut events = manager
            .subscribe(descriptor.id)
            .map_err(|error| error.to_string())?;
        manager
            .resize(descriptor.id, 100, 30)
            .map_err(|error| error.to_string())?;
        // The complete sentinel is absent from the command echo. A successful
        // test requires actual shell execution and the real nonzero exit code.
        manager
            .write(
                descriptor.id,
                b"printf '%s%s\\n' 'KODEWORK_' 'POSIX_7A31'; exit 7\n",
            )
            .map_err(|error| error.to_string())?;
        tokio::time::timeout(Duration::from_secs(15), async {
            const MARKER: &[u8] = b"KODEWORK_POSIX_7A31";
            let mut tail = Vec::new();
            let mut seen = false;
            while let Some(event) = events.recv().await {
                match event {
                    LocalTerminalEvent::Data { bytes } => {
                        tail.extend_from_slice(&bytes);
                        seen |= tail.windows(MARKER.len()).any(|window| window == MARKER);
                        let discard = tail.len().saturating_sub(MARKER.len() - 1);
                        drop(tail.drain(..discard));
                    }
                    LocalTerminalEvent::Exited { code } => {
                        if !seen || code != Some(7) {
                            return Err(format!(
                                "native shell result: marker_seen={seen}, exit={code:?}"
                            ));
                        }
                        return Ok(());
                    }
                    LocalTerminalEvent::Error { message } => {
                        return Err(format!("native shell PTY read failed: {message}"));
                    }
                }
            }
            Err("native shell event stream closed before exit".to_string())
        })
        .await
        .map_err(|_| "native shell round trip timed out".to_string())?
    }
    .await;
    manager.shutdown();
    result?;
    assert!(matches!(
        manager.write(descriptor.id, b"echo closed\n"),
        Err(LocalPtyError::Missing(id)) if id == descriptor.id
    ));
    Ok(())
}

#[test]
fn windows_terminal_kinds_are_rejected_on_unix() {
    let manager = LocalTerminalManager::new();
    for kind in [
        LocalTerminalKind::PowerShell,
        LocalTerminalKind::CommandPrompt,
        LocalTerminalKind::Wsl,
    ] {
        assert!(matches!(
            manager.open(kind, None, 80, 24),
            Err(LocalPtyError::Pty(_))
        ));
    }
}
