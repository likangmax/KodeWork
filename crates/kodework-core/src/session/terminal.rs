use super::*;

impl SessionManager {
    /// Sends terminal input to a split pane (bounded by russh's own flow
    /// control; no per-character IPC here).
    pub async fn send_input(
        &self,
        host_id: HostId,
        pane_id: u32,
        bytes: &[u8],
    ) -> Result<(), String> {
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(format!(
                "terminal input exceeds {} MiB",
                MAX_INPUT_BYTES / (1024 * 1024)
            ));
        }
        let pty = self.pane_pty(host_id, pane_id)?;
        pty.write(bytes).await.map_err(|error| error.to_string())
    }

    pub async fn resize(
        &self,
        host_id: HostId,
        pane_id: u32,
        cols: u32,
        rows: u32,
    ) -> Result<(), String> {
        // Guard against degenerate sizes: a hidden/zeroed terminal would
        // otherwise send an invalid window-change to the remote PTY.
        let cols = cols.clamp(2, 512);
        let rows = rows.clamp(2, 512);
        let pty = self.pane_pty(host_id, pane_id)?;
        pty.resize(cols, rows)
            .await
            .map_err(|error| error.to_string())
    }

    /// Opens a PTY shell on the session and registers it as a split
    /// pane. Returns (pane id, ssh channel id) so the renderer can
    /// route events and input per pane.
    pub async fn open_pane(
        &self,
        host_id: HostId,
        cols: u32,
        rows: u32,
    ) -> Result<(u32, u32), String> {
        let cols = cols.clamp(2, 512);
        let rows = rows.clamp(2, 512);
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let connection = session
            .connection
            .lock()
            .map_err(|_| "connection lock poisoned".to_string())?
            .clone()
            .ok_or_else(|| "not connected".to_string())?;
        let pty = connection
            .open_pty(cols, rows)
            .await
            .map_err(|error| error.to_string())?;
        let channel_id = pty.channel_id();
        let pane_id = session.next_pane.fetch_add(1, Ordering::SeqCst);
        let rejected_pty = {
            let mut panes = session
                .panes
                .lock()
                .map_err(|_| "panes lock poisoned".to_string())?;
            if panes.len() >= MAX_PANES_PER_HOST {
                Some(pty)
            } else {
                panes.insert(pane_id, Arc::new(pty));
                None
            }
        };
        if let Some(pty) = rejected_pty {
            let _ = pty.close().await;
            session
                .pending_events
                .lock()
                .map_err(|_| "pending events lock poisoned".to_string())?
                .remove(&channel_id);
            return Err(format!(
                "a host may have at most {MAX_PANES_PER_HOST} open terminal panes"
            ));
        }
        Ok((pane_id, channel_id))
    }

    /// Closes a split pane (idempotent).
    pub fn close_pane(&self, host_id: HostId, pane_id: u32) -> Result<(), String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let removed = session
            .panes
            .lock()
            .map_err(|_| "panes lock poisoned".to_string())?
            .remove(&pane_id);
        if let Some(pty) = removed {
            session
                .pending_events
                .lock()
                .map_err(|_| "pending events lock poisoned".to_string())?
                .remove(&pty.channel_id());
        }
        Ok(())
    }

    fn pane_pty(&self, host_id: HostId, pane_id: u32) -> Result<Arc<SshPty>, String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let guard = session
            .panes
            .lock()
            .map_err(|_| "panes lock poisoned".to_string())?;
        guard
            .get(&pane_id)
            .cloned()
            .ok_or_else(|| format!("no pane {pane_id} for host"))
    }

    /// Resolves the first live pane (lowest id). Used by features that
    /// target "the terminal" without a specific pane id so they keep
    /// working after pane 0 is closed.
    pub(super) fn first_pane_pty(&self, host_id: HostId) -> Result<Arc<SshPty>, String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        let guard = session
            .panes
            .lock()
            .map_err(|_| "panes lock poisoned".to_string())?;
        let pane_id = guard
            .keys()
            .copied()
            .min()
            .ok_or_else(|| "没有打开的终端".to_string())?;
        guard
            .get(&pane_id)
            .cloned()
            .ok_or_else(|| format!("no pane {pane_id} for host"))
    }
}
