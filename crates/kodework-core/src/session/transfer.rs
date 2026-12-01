use super::*;

impl SessionManager {
    /// Returns the lazily opened SFTP subsystem for the current
    /// transport generation (reused across calls; reset on reconnect).
    pub async fn sftp_session(
        &self,
        host_id: HostId,
    ) -> Result<Arc<russh_sftp::client::SftpSession>, String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        if let Some(existing) = session
            .sftp
            .lock()
            .map_err(|_| "sftp lock poisoned".to_string())?
            .clone()
        {
            return Ok(existing);
        }
        let connection = session
            .connection
            .lock()
            .map_err(|_| "connection lock poisoned".to_string())?
            .clone()
            .ok_or_else(|| "not connected".to_string())?;
        let sftp = connection.sftp().await.map_err(|error| error.to_string())?;
        {
            let mut guard = session
                .sftp
                .lock()
                .map_err(|_| "sftp lock poisoned".to_string())?;
            // Lost the creation race: another caller opened a subsystem
            // while we were awaiting; reuse theirs and drop ours.
            if let Some(existing) = guard.as_ref() {
                return Ok(Arc::clone(existing));
            }
            *guard = Some(Arc::clone(&sftp));
        }
        Ok(sftp)
    }

    /// Returns the per-host transfer manager (created on first use; the
    /// transfer event stream is always pumped so no transfer can stall).
    pub async fn sftp_manager(&self, host_id: HostId) -> Result<Arc<TransferManager>, String> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?;
        {
            let guard = session
                .transfers
                .lock()
                .map_err(|_| "transfer lock poisoned".to_string())?;
            if let Some(slot) = guard.as_ref() {
                return Ok(Arc::clone(&slot.manager));
            }
        }
        let sftp = self.sftp_session(host_id).await?;
        let backend: Arc<dyn SftpBackend> = Arc::new(RusshSftpBackend::new(sftp));
        let (manager, events) = TransferManager::new_with_leases(
            backend,
            DEFAULT_MAX_CONCURRENCY,
            512,
            Arc::clone(&self.transfer_leases),
            host_id.as_uuid().simple().to_string(),
        );
        let manager = Arc::new(manager);
        let subscribers = Arc::new(Mutex::new(Vec::new()));
        let dropped_events = Arc::new(AtomicU64::new(0));
        tokio::spawn(pump_transfer_events(
            events,
            Arc::clone(&subscribers),
            Arc::clone(&dropped_events),
            Arc::clone(&manager),
        ));
        {
            let mut guard = session
                .transfers
                .lock()
                .map_err(|_| "transfer lock poisoned".to_string())?;
            // Lost the creation race: reuse the manager another caller
            // installed while we were opening the SFTP session. Our own
            // pump exits once its event channel closes (manager drop).
            if let Some(slot) = guard.as_ref() {
                return Ok(Arc::clone(&slot.manager));
            }
            *guard = Some(TransferSlot {
                manager: Arc::clone(&manager),
                subscribers,
                dropped_events,
            });
        }
        Ok(manager)
    }

    /// Subscribes to transfer events. The first subscription becomes the
    /// primary stream (backpressure); later ones are best-effort mirrors.
    pub fn subscribe_transfers(&self, host_id: HostId) -> Option<mpsc::Receiver<TransferEvent>> {
        let session = self.sessions.lock().ok()?.get(&host_id).cloned()?;
        let binding = session.transfers.lock().ok()?;
        let slot = binding.as_ref()?;
        let (tx, rx) = mpsc::channel(256);
        slot.subscribers.lock().ok()?.push(tx);
        Some(rx)
    }

    /// Lists a remote directory over SFTP.
    pub async fn sftp_list(
        &self,
        host_id: HostId,
        path: &str,
    ) -> Result<Vec<RemoteFileMeta>, String> {
        validate_remote_path(path).map_err(|error| error.to_string())?;
        let sftp = self.sftp_session(host_id).await?;
        let backend = RusshSftpBackend::new(sftp);
        let mut entries = backend
            .list(path)
            .await
            .map_err(|error| error.to_string())?;
        // Keep a pathological remote directory from flooding the IPC bridge
        // and the renderer. The UI advertises this same bounded page size.
        entries.truncate(5_000);
        entries.sort_by(|left, right| {
            right.is_dir.cmp(&left.is_dir).then_with(|| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
            })
        });
        Ok(entries)
    }

    /// Enqueues an upload through the transfer manager.
    pub async fn sftp_upload(
        &self,
        host_id: HostId,
        local_path: &str,
        remote_path: &str,
        resume: bool,
    ) -> Result<TransferId, String> {
        if !std::path::Path::new(local_path).is_absolute() {
            return Err("本地路径必须是绝对路径".to_string());
        }
        validate_remote_path(remote_path).map_err(|error| error.to_string())?;
        let manager = self.sftp_manager(host_id).await?;
        let request = TransferRequest {
            local_path: local_path.to_string(),
            remote_path: remote_path.to_string(),
            direction: TransferDirection::Upload,
            resume,
        };
        manager
            .enqueue(request, 2)
            .await
            .map_err(|error| error.to_string())
    }

    /// Uploads an asset and waits until the remote atomic rename has
    /// completed. Callers may safely expose the remote path after this
    /// method returns.
    pub async fn sftp_upload_and_wait(
        &self,
        host_id: HostId,
        local_path: &str,
        remote_path: &str,
    ) -> Result<TransferId, String> {
        if !std::path::Path::new(local_path).is_absolute() {
            return Err("本地路径必须是绝对路径".to_string());
        }
        validate_remote_path(remote_path).map_err(|error| error.to_string())?;
        let manager = self.sftp_manager(host_id).await?;
        let request = TransferRequest {
            local_path: local_path.to_string(),
            remote_path: remote_path.to_string(),
            direction: TransferDirection::Upload,
            resume: true,
        };
        manager
            .enqueue_and_wait(request, 2)
            .await
            .map_err(|error| error.to_string())
    }

    /// Enqueues a download through the transfer manager.
    pub async fn sftp_download(
        &self,
        host_id: HostId,
        remote_path: &str,
        local_path: &str,
        resume: bool,
    ) -> Result<TransferId, String> {
        if !std::path::Path::new(local_path).is_absolute() {
            return Err("本地路径必须是绝对路径".to_string());
        }
        validate_remote_path(remote_path).map_err(|error| error.to_string())?;
        let manager = self.sftp_manager(host_id).await?;
        let request = TransferRequest {
            local_path: local_path.to_string(),
            remote_path: remote_path.to_string(),
            direction: TransferDirection::Download,
            resume,
        };
        manager
            .enqueue(request, 2)
            .await
            .map_err(|error| error.to_string())
    }

    pub fn sftp_pause(&self, host_id: HostId, transfer_id: TransferId) -> Result<(), String> {
        let binding = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?
            .transfers
            .lock()
            .map_err(|_| "transfer lock poisoned".to_string())?
            .as_ref()
            .ok_or_else(|| "no transfer manager for host".to_string())?
            .manager
            .pause(transfer_id)
            .map_err(|error| error.to_string());
        binding
    }

    pub fn sftp_resume(&self, host_id: HostId, transfer_id: TransferId) -> Result<(), String> {
        let binding = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?
            .transfers
            .lock()
            .map_err(|_| "transfer lock poisoned".to_string())?
            .as_ref()
            .ok_or_else(|| "no transfer manager for host".to_string())?
            .manager
            .resume(transfer_id)
            .map_err(|error| error.to_string());
        binding
    }

    pub fn sftp_cancel(&self, host_id: HostId, transfer_id: TransferId) -> Result<(), String> {
        let binding = self
            .sessions
            .lock()
            .map_err(|_| "session registry poisoned".to_string())?
            .get(&host_id)
            .cloned()
            .ok_or_else(|| "no session for host".to_string())?
            .transfers
            .lock()
            .map_err(|_| "transfer lock poisoned".to_string())?
            .as_ref()
            .ok_or_else(|| "no transfer manager for host".to_string())?
            .manager
            .cancel(transfer_id)
            .map_err(|error| error.to_string());
        binding
    }

    /// Number of transfer events dropped from mirror subscriptions.
    #[must_use]
    pub fn transfer_dropped_events(&self, host_id: HostId) -> u64 {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                sessions.get(&host_id).and_then(|session| {
                    session.transfers.lock().ok().and_then(|guard| {
                        guard
                            .as_ref()
                            .map(|slot| slot.dropped_events.load(Ordering::SeqCst))
                    })
                })
            })
            .unwrap_or(0)
    }
}
