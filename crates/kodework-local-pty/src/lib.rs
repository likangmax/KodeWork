#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unreachable))]
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;

const MAX_SESSIONS: usize = 20;
const MAX_PENDING_EVENTS: usize = 128;
const EVENT_QUEUE: usize = 256;
const CHUNK_SIZE: usize = 32 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LocalTerminalKind {
    PowerShell,
    CommandPrompt,
    Wsl,
    PosixShell,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalTerminalDescriptor {
    pub id: u32,
    pub kind: LocalTerminalKind,
    pub label: String,
}

/// Events emitted by a local terminal session. `Exited::code` is `None` when
/// the child could not be reaped in time; reporting a definite `0` there told
/// the user that a failed command had succeeded.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalTerminalEvent {
    Data { bytes: Vec<u8> },
    Exited { code: Option<u32> },
    Error { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalTerminalCapabilities {
    pub powershell: bool,
    pub command_prompt: bool,
    pub wsl: bool,
    pub wsl_distributions: Vec<String>,
    pub posix_shell: bool,
}

#[derive(Debug, Error)]
pub enum LocalPtyError {
    #[error("local terminal limit reached (maximum {MAX_SESSIONS})")]
    LimitReached,
    #[error("local terminal {0} does not exist")]
    Missing(u32),
    #[error("local terminal lock is poisoned")]
    Poisoned,
    #[error("invalid WSL distribution: {0}")]
    InvalidDistribution(String),
    #[error("PTY error: {0}")]
    Pty(String),
    #[error("I/O error: {0}")]
    Io(String),
}

struct LocalSession {
    descriptor: LocalTerminalDescriptor,
    writer: Mutex<Box<dyn Write + Send>>,
    /// `None` once the session is closed. Closing has to be able to *drop* the
    /// master handle to release the pseudoconsole, which a plain `Box` cannot do.
    master: Mutex<Option<Box<dyn MasterPty + Send>>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    subscriber: Mutex<Option<tokio::sync::mpsc::Sender<LocalTerminalEvent>>>,
    pending: Mutex<VecDeque<LocalTerminalEvent>>,
}

#[derive(Clone)]
pub struct LocalTerminalManager {
    sessions: Arc<Mutex<HashMap<u32, Arc<LocalSession>>>>,
    next_id: Arc<Mutex<u32>>,
}

impl Default for LocalTerminalManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalTerminalManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(Mutex::new(1)),
        }
    }

    pub fn capabilities() -> LocalTerminalCapabilities {
        let powershell =
            cfg!(windows) && (command_exists("pwsh.exe") || command_exists("powershell.exe"));
        let command_prompt = cfg!(windows) && command_exists("cmd.exe");
        let wsl_available = cfg!(windows) && command_exists("wsl.exe");
        let distributions = if wsl_available {
            list_wsl_distributions()
        } else {
            Vec::new()
        };
        LocalTerminalCapabilities {
            powershell,
            command_prompt,
            wsl: wsl_available,
            wsl_distributions: distributions,
            posix_shell: cfg!(unix) && Path::new("/bin/sh").is_file(),
        }
    }

    pub fn open(
        &self,
        kind: LocalTerminalKind,
        distribution: Option<String>,
        cols: u16,
        rows: u16,
    ) -> Result<LocalTerminalDescriptor, LocalPtyError> {
        self.open_with_options(kind, distribution, cols, rows, false)
    }

    fn open_with_options(
        &self,
        kind: LocalTerminalKind,
        distribution: Option<String>,
        cols: u16,
        rows: u16,
        no_profile: bool,
    ) -> Result<LocalTerminalDescriptor, LocalPtyError> {
        // Capacity is checked up front, but the registry lock is released before
        // the process is spawned: a cold PowerShell/WSL start can take seconds,
        // and holding the registry across it stalled write/resize/close for
        // every other terminal. The bound is re-checked under the lock before
        // insertion, so the limit still holds exactly.
        {
            let sessions = self.sessions.lock().map_err(|_| LocalPtyError::Poisoned)?;
            if sessions.len() >= MAX_SESSIONS {
                return Err(LocalPtyError::LimitReached);
            }
        }
        let (program, args, label) =
            command_plan_with_options(&kind, distribution.as_deref(), no_profile)?;
        let id = {
            let mut next = self.next_id.lock().map_err(|_| LocalPtyError::Poisoned)?;
            let id = *next;
            *next = next.wrapping_add(1).max(1);
            id
        };
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: rows.clamp(2, 512),
                cols: cols.clamp(2, 512),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| LocalPtyError::Pty(e.to_string()))?;
        let mut command = CommandBuilder::new(program);
        command.args(args);
        if no_profile && kind == LocalTerminalKind::PosixShell {
            // The native smoke test must not depend on an inherited startup file.
            command.env("ENV", "");
        }
        let child = pty
            .slave
            .spawn_command(command)
            .map_err(|e| LocalPtyError::Pty(e.to_string()))?;
        // The parent must release its copy of the slave-side handles after
        // spawning. Keeping them open can prevent ConPTY from delivering
        // output/EOF and leaves both the reader and child waiting forever.
        drop(pty.slave);
        let reader = pty
            .master
            .try_clone_reader()
            .map_err(|e| LocalPtyError::Pty(e.to_string()))?;
        let writer = pty
            .master
            .take_writer()
            .map_err(|e| LocalPtyError::Pty(e.to_string()))?;
        let descriptor = LocalTerminalDescriptor { id, kind, label };
        let session = Arc::new(LocalSession {
            descriptor: descriptor.clone(),
            writer: Mutex::new(writer),
            master: Mutex::new(Some(pty.master)),
            child: Mutex::new(child),
            subscriber: Mutex::new(None),
            pending: Mutex::new(VecDeque::new()),
        });
        {
            let mut sessions = self.sessions.lock().map_err(|_| LocalPtyError::Poisoned)?;
            // Another open may have taken the last slot while this one spawned.
            if sessions.len() >= MAX_SESSIONS {
                drop(sessions);
                let mut child = session.child.lock().map_err(|_| LocalPtyError::Poisoned)?;
                let _ = child.kill();
                return Err(LocalPtyError::LimitReached);
            }
            sessions.insert(id, Arc::clone(&session));
        }
        if let Err(error) = spawn_reader(Arc::clone(&session), reader) {
            // A session without a reader can never deliver output or an exit
            // event, so it must not be reported as opened.
            if let Ok(mut sessions) = self.sessions.lock() {
                sessions.remove(&id);
            }
            let mut child = session.child.lock().map_err(|_| LocalPtyError::Poisoned)?;
            let _ = child.kill();
            return Err(LocalPtyError::Io(format!(
                "local terminal reader thread failed to start: {error}"
            )));
        }
        Ok(descriptor)
    }

    pub fn subscribe(
        &self,
        id: u32,
    ) -> Result<tokio::sync::mpsc::Receiver<LocalTerminalEvent>, LocalPtyError> {
        let session = self.get(id)?;
        let (sender, receiver) = tokio::sync::mpsc::channel(EVENT_QUEUE);
        {
            let mut subscriber = session
                .subscriber
                .lock()
                .map_err(|_| LocalPtyError::Poisoned)?;
            *subscriber = Some(sender.clone());
        }
        let mut pending = session
            .pending
            .lock()
            .map_err(|_| LocalPtyError::Poisoned)?;
        for event in pending.drain(..) {
            let _ = sender.try_send(event);
        }
        Ok(receiver)
    }

    pub fn write(&self, id: u32, bytes: &[u8]) -> Result<(), LocalPtyError> {
        if bytes.len() > 256 * 1024 {
            return Err(LocalPtyError::Io("input payload exceeds 256 KiB".into()));
        }
        let session = self.get(id)?;
        let mut writer = session.writer.lock().map_err(|_| LocalPtyError::Poisoned)?;
        writer
            .write_all(bytes)
            .map_err(|e| LocalPtyError::Io(e.to_string()))?;
        writer.flush().map_err(|e| LocalPtyError::Io(e.to_string()))
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> Result<(), LocalPtyError> {
        let session = self.get(id)?;
        let mut master = session.master.lock().map_err(|_| LocalPtyError::Poisoned)?;
        let master = master.as_mut().ok_or(LocalPtyError::Missing(id))?;
        master
            .resize(PtySize {
                rows: rows.clamp(2, 512),
                cols: cols.clamp(2, 512),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| LocalPtyError::Pty(error.to_string()))
    }

    pub fn close(&self, id: u32) -> Result<(), LocalPtyError> {
        let session = self
            .sessions
            .lock()
            .map_err(|_| LocalPtyError::Poisoned)?
            .remove(&id)
            .ok_or(LocalPtyError::Missing(id))?;
        {
            let mut child = session.child.lock().map_err(|_| LocalPtyError::Poisoned)?;
            let _ = child.kill();
        }
        // Dropping the master handle closes the pseudoconsole, which is what
        // unblocks the reader thread. `kill()` alone is not enough: a ConPTY or
        // WSL process tree can keep the console open, and the reader thread owns
        // an Arc of this session (and therefore the pseudoconsole), so without
        // this the thread, the console and the process could all outlive close().
        if let Ok(mut master) = session.master.lock() {
            drop(master.take());
        }
        Ok(())
    }

    pub fn shutdown(&self) {
        let ids = self
            .sessions
            .lock()
            .ok()
            .map(|sessions| sessions.keys().copied().collect::<Vec<_>>())
            .unwrap_or_default();
        for id in ids {
            let _ = self.close(id);
        }
    }

    fn get(&self, id: u32) -> Result<Arc<LocalSession>, LocalPtyError> {
        self.sessions
            .lock()
            .map_err(|_| LocalPtyError::Poisoned)?
            .get(&id)
            .cloned()
            .ok_or(LocalPtyError::Missing(id))
    }
}

/// Starts the output reader. The spawn error is returned rather than discarded
/// so the caller can refuse to report a terminal that can never produce output.
fn spawn_reader(
    session: Arc<LocalSession>,
    mut reader: Box<dyn Read + Send>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name(format!("kodework-local-pty-{}", session.descriptor.id))
        .spawn(move || {
            let mut buffer = vec![0_u8; CHUNK_SIZE];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => {
                        emit(
                            &session,
                            LocalTerminalEvent::Exited {
                                code: child_exit_code(&session),
                            },
                        );
                        break;
                    }
                    Ok(size) => emit(
                        &session,
                        LocalTerminalEvent::Data {
                            bytes: buffer[..size].to_vec(),
                        },
                    ),
                    Err(error) => {
                        if error.kind() == std::io::ErrorKind::Interrupted {
                            continue;
                        }
                        // On Unix, closing the slave PTY can surface as a read
                        // error rather than EOF. Only report a known exit when
                        // the actual child status is available; otherwise keep
                        // the original I/O diagnostic.
                        #[cfg(unix)]
                        if let Some(code) = child_exit_code(&session) {
                            emit(&session, LocalTerminalEvent::Exited { code: Some(code) });
                            break;
                        }
                        emit(
                            &session,
                            LocalTerminalEvent::Error {
                                message: error.to_string(),
                            },
                        );
                        break;
                    }
                }
            }
        })
        .map(|_handle| ())
}

/// Reap the child to report its real exit status.
///
/// EOF on the pseudoconsole often arrives before the child has been waited on,
/// so a single `try_wait()` returns `None`; that used to be reported as exit
/// code 0, which claimed success for a command that had actually failed. This
/// runs on the reader thread, where a short bounded wait is safe, and returns
/// `None` (unknown) rather than inventing a status when the wait runs out.
fn child_exit_code(session: &LocalSession) -> Option<u32> {
    const REAP_ATTEMPTS: u32 = 50;
    const REAP_INTERVAL: Duration = Duration::from_millis(20);

    let mut child = session.child.lock().ok()?;
    for _ in 0..=REAP_ATTEMPTS {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.exit_code()),
            Ok(None) => std::thread::sleep(REAP_INTERVAL),
            Err(_) => return None,
        }
    }
    None
}

fn emit(session: &LocalSession, event: LocalTerminalEvent) {
    let sender = session
        .subscriber
        .lock()
        .ok()
        .and_then(|subscriber| subscriber.clone());
    if let Some(sender) = sender {
        if sender.blocking_send(event.clone()).is_ok() {
            return;
        }
        if let Ok(mut subscriber) = session.subscriber.lock() {
            *subscriber = None;
        }
    }
    if let Ok(mut pending) = session.pending.lock() {
        if pending.len() >= MAX_PENDING_EVENTS {
            pending.pop_front();
        }
        pending.push_back(event);
    }
}

fn command_plan_with_options(
    kind: &LocalTerminalKind,
    distribution: Option<&str>,
    no_profile: bool,
) -> Result<(OsString, Vec<OsString>, String), LocalPtyError> {
    if !cfg!(windows) && !matches!(kind, LocalTerminalKind::PosixShell) {
        return Err(LocalPtyError::Pty(
            "Windows local terminal requested on a non-Windows platform".into(),
        ));
    }
    match kind {
        LocalTerminalKind::PosixShell => {
            if !cfg!(unix) || !Path::new("/bin/sh").is_file() {
                return Err(LocalPtyError::Pty(
                    "POSIX shell is unavailable on this platform".into(),
                ));
            }
            // A fixed, system-provided interactive shell is a narrow first
            // native adapter, not arbitrary executable selection.
            Ok(("/bin/sh".into(), vec!["-i".into()], "POSIX sh".into()))
        }
        LocalTerminalKind::PowerShell => {
            // Windows PowerShell is part of the OS and is the most reliable
            // ConPTY target. Developer-tool runtimes can inject a private
            // pwsh.exe into PATH that is discoverable but not independently
            // launchable outside that tool's process environment.
            let program = resolve_command("powershell.exe")
                .or_else(|| resolve_command("pwsh.exe"))
                .ok_or_else(|| LocalPtyError::Pty("PowerShell 未安装或不在 PATH 中".into()))?;
            let mut args = vec!["-NoLogo".into()];
            if no_profile {
                args.push("-NoProfile".into());
            }
            Ok((program, args, "PowerShell".into()))
        }
        LocalTerminalKind::CommandPrompt => Ok((
            resolve_command("cmd.exe")
                .ok_or_else(|| LocalPtyError::Pty("cmd.exe 不在 PATH 中".into()))?,
            vec!["/Q".into()],
            "命令提示符".into(),
        )),
        LocalTerminalKind::Wsl => {
            if !command_exists("wsl.exe") {
                return Err(LocalPtyError::Pty(
                    "WSL 未安装或 wsl.exe 不在 PATH 中".into(),
                ));
            }
            let name = distribution
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| LocalPtyError::InvalidDistribution("未选择 WSL 发行版".into()))?;
            let names = list_wsl_distributions();
            if !names.iter().any(|item| item == name) {
                return Err(LocalPtyError::InvalidDistribution(name.into()));
            }
            Ok((
                resolve_command("wsl.exe")
                    .ok_or_else(|| LocalPtyError::Pty("wsl.exe 不在 PATH 中".into()))?,
                vec!["--distribution".into(), name.into()],
                format!("WSL · {name}"),
            ))
        }
    }
}

fn command_exists(program: &str) -> bool {
    resolve_command(program).is_some()
}

fn resolve_command(program: &str) -> Option<OsString> {
    #[cfg(windows)]
    {
        let output = hidden_command("where.exe").arg(program).output().ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|candidate| !candidate.is_empty() && Path::new(candidate).is_file())
            .map(OsString::from)
    }
    #[cfg(not(windows))]
    {
        let output = hidden_command("which").arg(program).output().ok()?;
        if !output.status.success() {
            return None;
        }
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .find(|candidate| !candidate.is_empty() && Path::new(candidate).is_file())
            .map(OsString::from)
    }
}

#[cfg(windows)]
fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(program);
    command.creation_flags(0x0800_0000);
    command
}
#[cfg(not(windows))]
fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    Command::new(program)
}

fn list_wsl_distributions() -> Vec<String> {
    let Some(executable) = resolve_command("wsl.exe") else {
        return Vec::new();
    };
    let output = match hidden_command(&executable)
        .args(["--list", "--quiet"])
        .output()
    {
        Ok(output) => output,
        Err(_) => return Vec::new(),
    };
    if !output.status.success() {
        return Vec::new();
    }
    decode_wsl_distributions(&output.stdout)
}

fn decode_wsl_distributions(input: &[u8]) -> Vec<String> {
    let mut bytes = input.to_vec();
    if bytes.starts_with(&[0xFF, 0xFE]) {
        bytes = bytes[2..].to_vec();
    }
    let text = if bytes.len() >= 2 && bytes.iter().skip(1).step_by(2).all(|byte| *byte == 0) {
        let (pairs, _) = bytes.as_chunks::<2>();
        let units = pairs
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect::<Vec<_>>();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    };
    text.lines()
        .map(|line| {
            line.trim_matches('\0')
                .trim()
                .trim_start_matches('*')
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::decode_wsl_distributions;

    #[cfg(windows)]
    static CONPTY_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Streaming detector for the VT cursor-position request ESC[6n. The
    /// request may be split between arbitrary ConPTY data event boundaries.
    /// Detect each occurrence exactly once, rather than repeatedly scanning
    /// all accumulated output and answering only the first request.
    #[cfg(windows)]
    #[derive(Default)]
    struct CursorPositionQueryDetector {
        matched: usize,
    }

    #[cfg(windows)]
    impl CursorPositionQueryDetector {
        fn count_new(&mut self, bytes: &[u8]) -> usize {
            const QUERY: &[u8] = b"\x1b[6n";
            let mut found = 0;
            for &byte in bytes {
                if byte == QUERY[self.matched] {
                    self.matched += 1;
                    if self.matched == QUERY.len() {
                        found += 1;
                        self.matched = 0;
                    }
                } else {
                    self.matched = usize::from(byte == QUERY[0]);
                }
            }
            found
        }
    }

    #[cfg(windows)]
    #[test]
    fn cursor_position_detector_handles_split_and_repeated_requests() {
        let mut detector = CursorPositionQueryDetector::default();
        assert_eq!(detector.count_new(b"first\x1b["), 0);
        assert_eq!(detector.count_new(b"6nother\x1b[6n"), 2);
        assert_eq!(detector.count_new(b"plain output"), 0);
        assert_eq!(detector.count_new(b"\x1b[6"), 0);
        assert_eq!(detector.count_new(b"n\x1b[6n"), 2);
    }

    #[cfg(windows)]
    async fn wait_for_terminal_sentinel(
        manager: &super::LocalTerminalManager,
        id: u32,
        events: &mut tokio::sync::mpsc::Receiver<super::LocalTerminalEvent>,
        command: &[u8],
        sentinel: &str,
        timeout: std::time::Duration,
        query_detector: &mut CursorPositionQueryDetector,
    ) -> Result<(), String> {
        use std::time::Instant;

        let started = Instant::now();
        let deadline = started + timeout;
        let mut marker_tail = Vec::new();
        let marker = sentinel.as_bytes();
        let mut output_bytes = 0_usize;
        let mut data_events = 0_usize;
        let mut cursor_queries_answered = 0_usize;
        // Detect pathological query loops, but do not silently ignore a
        // legitimate second/third PSReadLine request on busy Windows runners.
        const MAX_CURSOR_QUERY_RESPONSES: usize = 16;
        // Queue the probe immediately.  A shell may emit a prompt only after
        // startup scripts and PSReadLine have initialized, so prompt shape is
        // not a reliable readiness protocol.  The command sits in the PTY
        // input buffer until the shell can consume it.
        manager
            .write(id, command)
            .map_err(|error| error.to_string())?;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "local terminal sentinel {sentinel} timed out after {:?}: {} data events, {} bytes, cursor-position queries answered={cursor_queries_answered}",
                    started.elapsed(),
                    data_events,
                    output_bytes,
                ));
            }
            let event = tokio::time::timeout(remaining, events.recv())
                .await
                .map_err(|_| {
                    format!(
                        "local terminal sentinel {sentinel} timed out after {:?}: {} data events, {} bytes, cursor-position queries answered={cursor_queries_answered}",
                        started.elapsed(),
                        data_events,
                        output_bytes,
                    )
                })?
                .ok_or_else(|| "local terminal event stream closed before readiness".to_string())?;
            match event {
                super::LocalTerminalEvent::Data { bytes } => {
                    data_events += 1;
                    // PowerShell/PSReadLine can ask for the cursor position
                    // more than once during startup. Every distinct request
                    // needs a reply. The counter survives split data events.
                    let queries = query_detector.count_new(&bytes);
                    if cursor_queries_answered + queries > MAX_CURSOR_QUERY_RESPONSES {
                        return Err(
                            "PowerShell requested excessive cursor positions before readiness"
                                .to_string(),
                        );
                    }
                    for _ in 0..queries {
                        manager
                            .write(id, b"\x1b[1;1R")
                            .map_err(|error| error.to_string())?;
                    }
                    cursor_queries_answered += queries;
                    output_bytes += bytes.len();
                    marker_tail.extend_from_slice(&bytes);
                    if marker_tail
                        .windows(marker.len())
                        .any(|window| window == marker)
                    {
                        return Ok(());
                    }
                    // Keep only the possible prefix of a split sentinel. No
                    // unbounded output retention or raw shell output in logs.
                    let keep = marker.len().saturating_sub(1);
                    let discard = marker_tail.len().saturating_sub(keep);
                    marker_tail.drain(..discard);
                }
                super::LocalTerminalEvent::Exited { code } => {
                    return Err(format!(
                        "local terminal exited with {code:?} before sentinel {sentinel}; {data_events} data events, {output_bytes} bytes"
                    ));
                }
                super::LocalTerminalEvent::Error { message } => {
                    return Err(format!("local PTY read failed before readiness: {message}"));
                }
            }
        }
    }

    #[cfg(windows)]
    async fn assert_real_terminal_round_trip(
        kind: super::LocalTerminalKind,
        readiness_command: &[u8],
        readiness_sentinel: &str,
        command: &[u8],
        sentinel: &str,
    ) -> Result<(), String> {
        let _conpty_guard = CONPTY_TEST_LOCK.lock().await;
        let manager = super::LocalTerminalManager::new();
        let descriptor = manager
            .open_with_options(kind.clone(), None, 80, 24, true)
            .map_err(|error| error.to_string())?;
        // Always kill test-owned children, including on subscribe failure or timeout.
        let result = async {
            let mut events = manager
                .subscribe(descriptor.id)
                .map_err(|error| error.to_string())?;
            let startup_timeout = if std::env::var_os("CI").is_some() {
                std::time::Duration::from_secs(30)
            } else {
                std::time::Duration::from_secs(15)
            };
            // Keep the VT query detector across both phases: PSReadLine can
            // issue a query after startup or split it across data events.
            let mut detector = CursorPositionQueryDetector::default();
            wait_for_terminal_sentinel(
                &manager,
                descriptor.id,
                &mut events,
                readiness_command,
                readiness_sentinel,
                startup_timeout,
                &mut detector,
            )
            .await?;
            wait_for_terminal_sentinel(
                &manager,
                descriptor.id,
                &mut events,
                command,
                sentinel,
                std::time::Duration::from_secs(15),
                &mut detector,
            )
            .await
        }
        .await;
        manager.shutdown();
        result
    }

    #[test]
    fn wsl_utf16_parser_handles_bom_and_markers() {
        let bytes = "Ubuntu\r\nDebian\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut bom = vec![0xff, 0xfe];
        bom.extend(bytes);
        assert_eq!(decode_wsl_distributions(&bom), vec!["Ubuntu", "Debian"]);
        assert_eq!(
            decode_wsl_distributions(b"* Ubuntu\r\n\r\nDebian\n"),
            vec!["Ubuntu", "Debian"]
        );
    }

    #[test]
    fn wsl_parser_rejects_empty_and_ignores_nul_lines() {
        assert!(decode_wsl_distributions(b"\0\r\n\n").is_empty());
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "current_thread")]
    async fn powershell_round_trip_uses_real_conpty() -> Result<(), String> {
        if !super::command_exists("pwsh.exe") && !super::command_exists("powershell.exe") {
            return Ok(());
        }
        assert_real_terminal_round_trip(
            super::LocalTerminalKind::PowerShell,
            // Build the marker from separate PowerShell string literals so
            // command echo cannot satisfy the readiness check accidentally.
            b"Write-Output ('KODEWORK_' + 'READY_PS_7A31')\r",
            "KODEWORK_READY_PS_7A31",
            b"Write-Output ('KODEWORK_' + 'ROUNDTRIP_PS_7A31')\r",
            "KODEWORK_ROUNDTRIP_PS_7A31",
        )
        .await
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "current_thread")]
    async fn command_prompt_round_trip_uses_real_conpty() -> Result<(), String> {
        if !super::command_exists("cmd.exe") {
            return Ok(());
        }
        assert_real_terminal_round_trip(
            super::LocalTerminalKind::CommandPrompt,
            b"echo KODEWORK_READY_CMD_7^A31\r",
            "KODEWORK_READY_CMD_7A31",
            b"echo KODEWORK_CMD_PTY_SENT^INEL\rexit\r",
            "KODEWORK_CMD_PTY_SENTINEL",
        )
        .await
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "current_thread")]
    async fn closed_terminal_rejects_io_and_resize() -> Result<(), super::LocalPtyError> {
        if !super::command_exists("cmd.exe") {
            return Ok(());
        }
        let _conpty_guard = CONPTY_TEST_LOCK.lock().await;
        let manager = super::LocalTerminalManager::new();
        let terminal = manager.open(super::LocalTerminalKind::CommandPrompt, None, 80, 24)?;
        manager.close(terminal.id)?;
        assert!(matches!(
            manager.write(terminal.id, b"echo should-not-run\r"),
            Err(super::LocalPtyError::Missing(id)) if id == terminal.id
        ));
        assert!(matches!(
            manager.resize(terminal.id, 80, 24),
            Err(super::LocalPtyError::Missing(id)) if id == terminal.id
        ));
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test(flavor = "current_thread")]
    async fn rapid_resize_is_bounded_and_session_limit_is_enforced(
    ) -> Result<(), super::LocalPtyError> {
        if !super::command_exists("cmd.exe") {
            return Ok(());
        }
        let _conpty_guard = CONPTY_TEST_LOCK.lock().await;
        let manager = super::LocalTerminalManager::new();
        let mut ids = Vec::new();
        for index in 0..super::MAX_SESSIONS {
            let terminal = manager.open(
                super::LocalTerminalKind::CommandPrompt,
                None,
                if index == 0 { 0 } else { 80 },
                if index == 0 { u16::MAX } else { 24 },
            )?;
            ids.push(terminal.id);
        }
        let primary = match ids.first() {
            Some(id) => *id,
            None => unreachable!("at least one terminal was opened"),
        };
        for size in 0..100_u16 {
            manager.resize(primary, size, u16::MAX - size)?;
        }
        assert!(matches!(
            manager.open(super::LocalTerminalKind::CommandPrompt, None, 80, 24),
            Err(super::LocalPtyError::LimitReached)
        ));
        manager.shutdown();
        Ok(())
    }
}
