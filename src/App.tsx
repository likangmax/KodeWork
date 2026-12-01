// Kodework main shell: host rail, connect flow with host-key
// confirmation, xterm terminal pane, status bar. No fabricated success.

import { useCallback, useEffect, useRef, useState } from 'react'
import './App.css'
import type { Action, HerdrAgentInfo, Host, HostKeyRequest, KeyboardInteractiveRequest, Project, RemoteFileMeta, Run, RunOutcome, Snippet, TmuxSession, TunnelInfo, UpdateCheck } from './api'
import {
  answerHostKey, answerKeyboardInteractive, asConnectError, connectHost, deleteHost, isDesktop,
  listHosts, pendingHostKeyRequests, pendingKeyboardInteractiveRequests, prepareHostNetwork, saveHost, saveHostPassword, saveTailscaleAuthKey, sessionState, subscribeSessionRuntime, disconnectHost, tailscaleRuntimeInfo,
  actionDelete, actionList, actionSave,
  closePane, herdrAgents, herdrAttach, herdrBridge, herdrBridgeStopById, herdrDetect, openPane,
  projectDelete, projectList, projectSave, runAction, runList, runReconcile, sendInput,
  autostartStatus, checkForUpdates, installUpdate, sftpCancel, sftpDownload, sftpList, sftpPause, sftpResume, sftpUpload, setAutostart, subscribeSftp,
  snippetDelete, snippetList, snippetSave,
  tmuxKill, tmuxList, tmuxNew,
  yaziAttach,
  tunnelClose, tunnelList, tunnelOpen,
} from './api'
import { Icon } from './icons'
import { FilesPanel } from './files/FilesPanel'
import { LocalTerminalWorkspace } from './terminal/LocalTerminalWorkspace'
import { TerminalWorkspace } from './terminal/TerminalWorkspace'
import { RuntimePanel } from './runtime/RuntimePanel'
import { useResumeRecovery } from './runtime/useResumeRecovery'
import { HostResponseScope } from './runtime/hostResponseScope'
import { HostDisconnectGate } from './runtime/hostDisconnectGate'
import { voiceDestination } from './terminal/voiceDestination'
import { SettingsPanel } from './settings/SettingsPanel'
import { HostEditor } from './settings/HostEditor'
import { useTheme } from './settings/useTheme'
import { useLanguage } from './settings/useLanguage'
import { LanguagePrompt } from './settings/LanguagePrompt'
import { translate } from './i18n'
import { isErrorMessage } from './message'
import { WorkspaceHeader } from './workspace/WorkspaceHeader'

const inputEncoder = new TextEncoder()

const newHost = (): Host => ({
  id: crypto.randomUUID(),
  label: 'New workstation',
  username: '',
  port: 22,
  auth_ref: null,
  auth_mode: 'Password',
  private_key_path: null,
  default_remote_path: '/',
  jump: null,
  addresses: [{ id: crypto.randomUUID(), kind: 'Tailscale', hostname_or_ip: '', port: 22, priority: 10, enabled: true }],
  tailscale: { enabled: true, mode: 'EmbeddedUserspace', device_name: null, auth_key_ref: null, state_dir: null },
  default_runtime: 'Tmux',
})

const firstAddress = (host: Host) => host.addresses.find((a) => a.enabled) ?? host.addresses[0]

const sameTmuxSessions = (a: TmuxSession[], b: TmuxSession[]) =>
  a.length === b.length && a.every((item, index) => {
    const other = b[index]
    return item.name === other.name && item.windows === other.windows && item.attached === other.attached && item.created === other.created
  })

const sameAgents = (a: HerdrAgentInfo[], b: HerdrAgentInfo[]) =>
  a.length === b.length && a.every((item, index) => {
    const other = b[index]
    return item.name === other.name && item.kind === other.kind && item.status === other.status && item.workspace_id === other.workspace_id && item.pane_id === other.pane_id
  })

type ConnectPhase = 'idle' | 'connecting' | 'ready' | 'failed'

export default function App() {
  const [hosts, setHosts] = useState<Host[]>([])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [hostScope] = useState(() => new HostResponseScope())
  const [disconnectGate] = useState(() => new HostDisconnectGate())
  const [draft, setDraft] = useState<Host | null>(null)
  const [message, setMessageState] = useState('')
  const [messageIsError, setMessageIsError] = useState(false)
  const messageTimer = useRef<number | null>(null)
  // Enhanced message: errors are highlighted and any message expires so a
  // later poll/success cannot permanently overwrite an important error.
  const setMessage = useCallback((text: string) => {
    const isError = isErrorMessage(text)
    setMessageState(text)
    setMessageIsError(isError)
    if (messageTimer.current !== null) window.clearTimeout(messageTimer.current)
    messageTimer.current = window.setTimeout(() => {
      setMessageState((current) => (current === text ? '' : current))
      setMessageIsError(false)
    }, isError ? 30000 : 10000)
  }, [])
  const [phase, setPhase] = useState<ConnectPhase>('idle')
  // Empty initial value: language is resolved below; render sites fall
  // back to the translated "disconnected" label until the first refresh.
  const [stateLabel, setStateLabel] = useState('')
  // Keep credentials out of React state/devtools snapshots. The value lives
  // only in the native input element until submit and is cleared immediately.
  const passwordInputRef = useRef<HTMLInputElement | null>(null)
  const privateKeyPassphraseRef = useRef<HTMLInputElement | null>(null)
  const tailscaleKeyInputRef = useRef<HTMLInputElement | null>(null)
  const [rememberPassword, setRememberPassword] = useState(false)
  const [promptPassword, setPromptPassword] = useState(false)
  const [hostKeyRequest, setHostKeyRequest] = useState<HostKeyRequest | null>(null)
  const [keyboardInteractiveRequest, setKeyboardInteractiveRequest] = useState<KeyboardInteractiveRequest | null>(null)
  const keyboardInteractiveInputs = useRef<HTMLInputElement[]>([])
  /** Dismiss the server-auth prompt and drop the detached DOM nodes that held
   *  typed passwords/one-time codes. Clearing only the request state would
   *  leave those values readable through the ref after the dialog is gone. */
  const dismissKeyboardInteractive = () => {
    keyboardInteractiveInputs.current = []
    setKeyboardInteractiveRequest(null)
  }
  const [herdrVersion, setHerdrVersion] = useState<string | null>(null)
  const [herdrMissing, setHerdrMissing] = useState(false)
  const [herdrError, setHerdrError] = useState<string | null>(null)
  const [agents, setAgents] = useState<HerdrAgentInfo[]>([])
  const [tmuxSessions, setTmuxSessions] = useState<TmuxSession[]>([])
  const [newTmuxName, setNewTmuxName] = useState('')
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [autoStart, setAutoStart] = useState(false)
  const [updateCheck, setUpdateCheck] = useState<UpdateCheck | null>(null)
  const [updateBusy, setUpdateBusy] = useState(false)
  const [theme, onThemeChange] = useTheme()
  const [language, onLanguageChange, needsLanguagePrompt] = useLanguage()
  const t = useCallback((key: Parameters<typeof translate>[1], ...args: string[]) => translate(language, key, ...args), [language])
  const latestT = useRef(t)
  latestT.current = t
  const [activeTab, setActiveTab] = useState<'terminal' | 'local' | 'files' | 'preview' | 'actions'>('terminal')
  const [panes, setPanes] = useState<{ id: number; channel: number }[]>([])
  const [splitDir, setSplitDir] = useState<'h' | 'v'>('h')
  const [runtimeOpen, setRuntimeOpen] = useState(false)
  const [tailscaleComponents, setTailscaleComponents] = useState<{ cli_available: boolean; daemon_available: boolean; bundled: boolean; bundled_version: string } | null>(null)
  const [terminalFocusMode, setTerminalFocusMode] = useState(false)
  const [filesPath, setFilesPath] = useState('/')
  const [files, setFiles] = useState<RemoteFileMeta[]>([])
  const [filesLoading, setFilesLoading] = useState(false)
  const [selectedRemote, setSelectedRemote] = useState<string | null>(null)
  const [transfers, setTransfers] = useState<Record<string, { status: string; transferred: number; total: number | null; speed: number; message?: string }>>({})
  const [tunnels, setTunnels] = useState<TunnelInfo[]>([])
  const [tunnelPanelOpen, setTunnelPanelOpen] = useState(false)
  const [tunnelLocal, setTunnelLocal] = useState('')
  const [tunnelRemoteHost, setTunnelRemoteHost] = useState('127.0.0.1')
  const [tunnelRemotePort, setTunnelRemotePort] = useState('3000')
  const [previewUrl, setPreviewUrl] = useState<string | null>(null)
  const [bridgeInfo, setBridgeInfo] = useState<{ local: string; socket: string; tunnelId: string; bridgeId: string } | null>(null)
  const [snippets, setSnippets] = useState<Snippet[]>([])
  const [snippetsOpen, setSnippetsOpen] = useState(false)
  const [snippetDraft, setSnippetDraft] = useState<Snippet | null>(null)
  const [projects, setProjects] = useState<Project[]>([])
  const [actionsByProject, setActionsByProject] = useState<Record<string, Action[]>>({})
  const [projectDraft, setProjectDraft] = useState<Project | null>(null)
  const [actionDraft, setActionDraft] = useState<Action | null>(null)
  const [runResult, setRunResult] = useState<RunOutcome | null>(null)
  const [runs, setRuns] = useState<Run[]>([])
  const [actionBusy, setActionBusy] = useState(false)
  const [confirmAction, setConfirmAction] = useState<Action | null>(null)
  const [micListening, setMicListening] = useState(false)
  const recognitionRef = useRef<any | null>(null)
  const runtimePoll = useRef<number | null>(null)
  const herdrMissingPolls = useRef(0)
  const connectSeq = useRef(0)
  const lastHostRef = useRef<Host | null>(null)
  const filesSeq = useRef(0)
  const selectedIdRef = useRef<string | null>(null)
  const pollRef = useRef<number | null>(null)
  const phaseRef = useRef<ConnectPhase>(phase)
  phaseRef.current = phase
  const panesRef = useRef(panes)
  panesRef.current = panes

  // Stale requests from A are invalid even when the user switches A -> B -> A.
  // Stable identity: every input it reads is a ref, the scope object or a state
  // setter, so the load effect below can depend on it without re-running.
  const chooseHostId = useCallback((id: string | null) => {
    if (selectedIdRef.current !== id) {
      // Cancel an in-flight browser recognition before it can type into B.
      recognitionRef.current?.abort?.()
      recognitionRef.current = null
      setMicListening(false)
      hostScope.select(id)
      connectSeq.current += 1
      filesSeq.current += 1
    }
    selectedIdRef.current = id
    setSelectedId(id)
  }, [hostScope])

  useEffect(() => () => {
    if (messageTimer.current !== null) window.clearTimeout(messageTimer.current)
    recognitionRef.current?.abort?.()
    recognitionRef.current = null
  }, [])

  const selected = hosts.find((h) => h.id === selectedId) ?? null
  const address = selected ? firstAddress(selected) : undefined
  selectedIdRef.current = selectedId

  useEffect(() => {
    if (!draft || !isDesktop()) return
    let active = true
    void tailscaleRuntimeInfo()
      .then((info) => { if (active) setTailscaleComponents(info) })
      .catch(() => { if (active) setTailscaleComponents(null) })
    return () => { active = false }
  }, [draft])

  useEffect(() => {
    let active = true
    const load = async () => {
      if (!isDesktop()) {
        if (active) setMessage(latestT.current('previewMode'))
        return
      }
      try {
        const loaded = await listHosts()
        if (!active) return
        setHosts(loaded)
        chooseHostId(loaded[0]?.id ?? null)
        setFilesPath(loaded[0]?.default_remote_path || '/')
        setMessage(loaded.length === 0 ? latestT.current('noWorkstationConfigured') : latestT.current('loadedWorkstations', String(loaded.length)))
      } catch (error) {
        if (active) setMessage(latestT.current('loadConfigFailed', String(error)))
      }
    }
    void load()
    return () => { active = false }
  }, [setMessage, chooseHostId])

  // Warm the selected embedded Tailscale path once per host selection.  The
  // previous implementation also warmed the first host during initial load
  // and depended on the entire `hosts` array, which could queue duplicate
  // daemon startups whenever host state changed.
  const selectedNetworkFingerprint = selected?.tailscale?.enabled && selected.tailscale.mode === 'EmbeddedUserspace'
    ? `${selected.id}:${selected.tailscale.state_dir ?? ''}:${selected.tailscale.auth_key_ref?.opaque_id ?? ''}`
    : ''
  useEffect(() => {
    if (!isDesktop() || !selectedId || !selectedNetworkFingerprint) return
    let active = true
    const timer = window.setTimeout(() => {
      if (active) void prepareHostNetwork(selectedId).catch(() => {})
    }, 120)
    return () => { active = false; window.clearTimeout(timer) }
  }, [selectedId, selectedNetworkFingerprint])

  // Poll for pending host-key decisions while connecting.
  useEffect(() => {
    if (phase !== 'connecting' || !selectedId) return
    let active = true
    let busy = false
    const isCurrent = hostScope.accepts(selectedId)
    const poll = async () => {
      if (!active || !isCurrent() || busy) return
      busy = true
      try {
        const requests = await pendingHostKeyRequests(selectedId)
        if (active && isCurrent()) {
          // The owner-specific snapshot is authoritative; remove timed-out
          // or cancelled dialogs instead of blocking the next prompt.
          setHostKeyRequest((current) =>
            current && requests.some((request) => request.request_id === current.request_id)
              ? current : (requests[0] ?? null))
        }
        const keyboardRequests = await pendingKeyboardInteractiveRequests(selectedId)
        if (active && isCurrent()) {
          setKeyboardInteractiveRequest((current) =>
            current && keyboardRequests.some((request) => request.request_id === current.request_id)
              ? current : (keyboardRequests[0] ?? null))
        }
      } catch { /* transient */ }
      finally { busy = false }
    }
    void poll()
    pollRef.current = window.setInterval(() => void poll(), 500)
    return () => {
      active = false
      if (pollRef.current !== null) window.clearInterval(pollRef.current)
      pollRef.current = null
    }
  }, [phase, selectedId, hostScope])

  const refreshState = useCallback(async (hostId: string) => {
    if (!isDesktop()) return
    const isCurrent = hostScope.accepts(hostId)
    try {
      const state = await sessionState(hostId)
      if (!isCurrent()) return
      const labels: Record<string, string> = {
        Disconnected: t('stateDisconnected'), ResolvingAddress: t('stateResolving'), Connecting: t('stateConnecting'),
        VerifyingHostKey: t('stateVerifyingHostKey'), Authenticating: t('stateAuthenticating'), Ready: t('stateReady'),
        Reconnecting: t('stateReconnecting'), WaitingForCredential: t('stateWaitingForCredential'), Failed: t('stateFailed'),
      }
      setStateLabel(labels[state] ?? state)
      setPhase(state === 'Ready' ? 'ready' : state === 'Failed' ? 'failed' : state === 'Disconnected' ? 'idle' : 'connecting')
    } catch { /* transient */ }
  }, [t, hostScope])

  useResumeRecovery(Boolean(selectedId && phase !== 'idle'), () => {
    if (selectedId) void refreshState(selectedId)
  })

  // The status label is stored as already-translated text, so switching the
  // interface language would otherwise leave the previous language in the
  // header until the next native state change. Re-derive it from the native
  // state, which is the source of truth for both the label and the phase.
  useEffect(() => {
    if (selectedId) void refreshState(selectedId)
  }, [language, selectedId, refreshState])

  // Poll remote runtime state (tmux sessions, herdr agents) while ready
  // and the runtime panel is actually visible.
  useEffect(() => {
    if (!isDesktop() || phase !== 'ready' || !selectedId || activeTab !== 'terminal' || !runtimeOpen) return
    let active = true
    let busy = false
    const id = selectedId
    const isCurrent = hostScope.accepts(id)
    const poll = async () => {
      if (!active || !isCurrent() || busy) return
      busy = true
      try {
        const sessionsPromise = tmuxList(id)
        const herdrPromise = (herdrVersion === null || herdrMissing)
          ? herdrDetect(id)
          : Promise.resolve(herdrVersion)
        const [sessionsResult, herdrResult] = await Promise.allSettled([sessionsPromise, herdrPromise])
        if (!active || !isCurrent()) return
        if (sessionsResult.status === 'fulfilled') {
          setTmuxSessions((previous) => sameTmuxSessions(previous, sessionsResult.value) ? previous : sessionsResult.value)
        }
        try {
          if (herdrResult.status === 'rejected') throw herdrResult.reason
          const version = herdrResult.value
          if (herdrVersion === null || herdrMissing) {
            herdrMissingPolls.current = 0
            setHerdrVersion(version)
            setHerdrMissing(false)
            setHerdrError(null)
          }
        } catch (error) {
          const detail = String(error)
          const definitelyMissing = /not installed|command not found|not recognized|找不到/i.test(detail) // i18n-exempt: matches remote tool output in either language, never displayed
          herdrMissingPolls.current = definitelyMissing ? herdrMissingPolls.current + 1 : 0
          setHerdrVersion(null)
          setHerdrMissing(definitelyMissing && herdrMissingPolls.current >= 3)
          setHerdrError(detail)
          setAgents((previous) => previous.length === 0 ? previous : [])
          return
        }
        try {
          const found = await herdrAgents(id)
          if (!active || !isCurrent()) return
          setAgents((previous) => sameAgents(previous, found) ? previous : found)
          setHerdrError(null)
        } catch (error) {
          if (!active || !isCurrent()) return
          setAgents((previous) => previous.length === 0 ? previous : [])
          setHerdrError(String(error))
        }
      } finally {
        busy = false
      }
    }
    void poll()
    runtimePoll.current = window.setInterval(() => void poll(), 8000)
    return () => {
      active = false
      if (runtimePoll.current !== null) window.clearInterval(runtimePoll.current)
      runtimePoll.current = null
    }

    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [phase, selectedId, activeTab, runtimeOpen, herdrMissing, herdrVersion])

  // Open the initial pane when a session becomes ready.
  useEffect(() => {
    if (phase !== 'ready' || !selectedId || !isDesktop() || panes.length > 0) return
    let active = true
    const isCurrent = hostScope.accepts(selectedId)
    void openPane(selectedId, 80, 24).then(([id, channel]) => {
      if (!active || !isCurrent()) {
        // React StrictMode double-runs effects in dev: the first run's
        // pane must be closed again or it becomes an orphan PTY on the
        // host until disconnect.
        void closePane(selectedId, id).catch(() => {})
        return
      }
      setPanes([{ id, channel }])
    }).catch((error) => { if (active && isCurrent()) setMessage(latestT.current('openTerminalFailed', String(error))) })
    return () => { active = false }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [phase, selectedId, activeTab])

  // Observe native connection supervision. The renderer updates its view and
  // prompts for credentials, but never owns reconnect timing or retry loops.
  useEffect(() => {
    if (!isDesktop() || !selectedId) return
    const isCurrent = hostScope.accepts(selectedId)
    const unsubscribe = subscribeSessionRuntime(selectedId, (snapshot) => {
        if (!isCurrent()) return
        const state = snapshot.state
        if (state === 'Reconnecting') {
          setStateLabel(latestT.current('stateReconnecting'))
          setPhase('connecting')
          // Panes belong to the dead transport: the backend cleared them
          // on attach, so drop the stale ids and let the ready-effect
          // reopen a fresh pane after the reconnect completes.
          setPanes([])
          const host = lastHostRef.current
          const canReconnectWithoutPassword = host && (
            host.auth_ref !== null ||
            host.auth_mode === 'PublicKey' ||
            host.auth_mode === 'SshAgent' ||
            host.auth_mode === 'KeyboardInteractive'
          )
          if (canReconnectWithoutPassword && host) {
            setMessage(latestT.current('reconnectAttempting'))
          } else if (host && host.auth_ref === null && host.auth_mode === 'Password') {
            setMessage(latestT.current('reconnectNeedsPassword'))
            setPromptPassword(true)
          }
        } else if (state === 'WaitingForCredential') {
          setPhase('connecting')
          setStateLabel(latestT.current('stateWaitingForCredential'))
          if (lastHostRef.current?.auth_mode === 'Password') {
            setMessage(latestT.current('reconnectNeedsCredential'))
            setPromptPassword(true)
          }
        } else if (state === 'Failed') {
          setPhase('failed')
          setStateLabel(latestT.current('stateFailed'))
        } else if (state === 'Ready') {
          if (phaseRef.current !== 'ready') {
            setPhase('ready')
            setStateLabel(latestT.current('stateReady'))
          }
        }
    })
    return unsubscribe
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedId])

  const onSplit = async (dir: 'h' | 'v') => {
    if (!selectedId) return
    const hostId = selectedId
    const isCurrent = hostScope.accepts(hostId)
    try {
      const [id, channel] = await openPane(hostId, 80, 24)
      if (!isCurrent()) {
        void closePane(hostId, id).catch(() => {})
        return
      }
      setPanes((items) => [...items, { id, channel }])
      setSplitDir(dir)
    } catch (error) {
      if (isCurrent()) setMessage(t('splitFailed', String(error)))
    }
  }

  const onClosePane = (id: number) => {
    if (!selectedId) return
    void closePane(selectedId, id).catch(() => {})
    setPanes((items) => items.filter((pane) => pane.id !== id))
  }

  const runConnect = async (host: Host, passwordValue?: string) => {
    const isCurrent = hostScope.accepts(host.id)
    if (!isCurrent()) return
    const seq = ++connectSeq.current
    // A previous fire-and-forget disconnect from A -> B must settle before
    // we dispatch a new transport for A after a rapid A -> B -> A switch.
    try {
      await disconnectGate.awaitPending(host.id)
    } catch (error) {
      if (seq === connectSeq.current && isCurrent()) {
        setPhase('failed')
        setMessage(t('connectFailed', String(error)))
      }
      return
    }
    if (seq !== connectSeq.current || !isCurrent()) return
    // A fresh transport generation must not receive words captured by an
    // earlier browser SpeechRecognition session for the same workstation.
    recognitionRef.current?.abort?.()
    recognitionRef.current = null
    setMicListening(false)
    lastHostRef.current = host
    // Any panes from a previous transport are invalid; they will be
    // reopened by the ready-effect once this connection establishes.
    setPanes([])
    setPromptPassword(false)
    setRememberPassword(false)
    setHostKeyRequest(null)
    dismissKeyboardInteractive()
    if (passwordInputRef.current) passwordInputRef.current.value = ''
    setPhase('connecting')
    setMessage(t('connectingTo', host.label))
    try {
      // Tracked so that a disconnect issued while this connect is still in flight
      // waits for it. The native session entry only exists after credential and
      // Tailscale resolution, so an early disconnect fails with "no session for
      // host" and this connect would otherwise complete with nothing tracking it.
      const result = await disconnectGate.trackConnect(host.id, connectHost(host, passwordValue))
      if (seq !== connectSeq.current || !isCurrent()) return
      setMessage(result)
      void refreshState(host.id)
    } catch (error) {
      if (seq !== connectSeq.current || !isCurrent()) return
      const connectError = asConnectError(error)
      if (connectError?.kind === 'CredentialRequired') {
        setPhase('failed')
        setStateLabel(t('stateFailed'))
        setMessage(t('credentialRequired'))
        setPromptPassword(true)
        return
      }
      setPhase('failed')
      setStateLabel(t('stateFailed'))
      setMessage(t('connectFailed', connectError?.detail ?? String(error)))
    }
  }

  const onConnectClick = () => {
    if (!selected) return
    if (selected.auth_mode === 'Password' && selected.auth_ref === null) {
      setPromptPassword(true)
    } else {
      void runConnect(selected)
    }
  }

  const onHostKeyDecision = async (decision: 'trust_once' | 'trust_and_save' | 'reject') => {
    if (!hostKeyRequest || !selectedId || hostKeyRequest.owner_host_id !== selectedId) return
    const isCurrent = hostScope.accepts(selectedId)
    try {
      const answered = await answerHostKey(selectedId, hostKeyRequest.request_id, decision)
      if (!isCurrent()) return
      setHostKeyRequest(null)
      if (!answered) setMessage(t('hostKeyApprovalExpired'))
    } catch (error) {
      if (isCurrent()) setMessage(t('hostKeyApprovalFailed', String(error)))
    }
  }
  const onKeyboardInteractiveAnswer = async () => {
    if (!keyboardInteractiveRequest || !selectedId || keyboardInteractiveRequest.owner_host_id !== selectedId) return
    const isCurrent = hostScope.accepts(selectedId)
    const responses = keyboardInteractiveRequest.prompts.map((_, index) => keyboardInteractiveInputs.current[index]?.value ?? '')
    keyboardInteractiveInputs.current.forEach((input) => { input.value = '' })
    const requestId = keyboardInteractiveRequest.request_id
    dismissKeyboardInteractive()
    try {
      const answered = await answerKeyboardInteractive(selectedId, requestId, responses)
      if (isCurrent() && !answered) setMessage(t('keyboardInteractiveExpired'))
    } catch (error) {
      if (isCurrent()) setMessage(t('keyboardInteractiveSubmitFailed', String(error)))
    }
  }
  const saveDraft = async () => {
    if (!draft) return
    if (!draft.label.trim() || !draft.username.trim() || !firstAddress(draft)?.hostname_or_ip.trim()) {
      setMessage(t('fillRequiredFields'))
      return
    }
    if (isDesktop()) {
      const editingActiveHost = selectedId === draft.id && (phase === 'ready' || phase === 'connecting' || disconnectGate.isConnecting(draft.id))
      const previousHost = selected
      const previousPhase = phase
      if (editingActiveHost) {
        // Editing the live host replaces its credentials and route, so the old
        // transport has to be gone before the new configuration is stored.
        // Report a failed disconnect as a disconnect problem, not a save problem.
        try {
          await disconnectGate.enqueueAfterConnect(draft.id, () => disconnectHost(draft.id))
        } catch (error) {
          setMessage(t('disconnectFailed', draft.label, String(error)))
          return
        }
      }
      try {
        await saveHost(draft)
        let storedDraft = draft
        const privateKeyPassphrase = privateKeyPassphraseRef.current?.value ?? ''
        if (draft.auth_mode === 'PublicKey' && privateKeyPassphrase) {
          storedDraft = await saveHostPassword(draft, privateKeyPassphrase)
        }
        if (privateKeyPassphraseRef.current) privateKeyPassphraseRef.current.value = ''
        const tailscaleKey = tailscaleKeyInputRef.current?.value ?? ''
        if (tailscaleKey.trim()) {
          const storedHost = await saveTailscaleAuthKey(draft.id, tailscaleKey)
          if (tailscaleKeyInputRef.current) tailscaleKeyInputRef.current.value = ''
          setHosts((items) => [...items.filter((h) => h.id !== storedHost.id), storedHost].sort((a, b) => a.label.localeCompare(b.label)))
          if (!editingActiveHost) disconnectLiveHost(previousHost, previousPhase)
          adoptHostSelection(storedHost)
          setDraft(null)
          setMessage(editingActiveHost
            ? t('hostAndTailscaleSavedDisconnected')
            : t('hostAndTailscaleSaved'))
          return
        }
        setHosts((items) => [...items.filter((h) => h.id !== storedDraft.id), storedDraft].sort((a, b) => a.label.localeCompare(b.label)))
        // Saving a different (usually brand-new) workstation also changes the
        // selection, so it must run the same teardown as a sidebar click.
        // Skipping it left the header reporting the previous host as connected
        // while its panes were re-pointed at a host that has no session.
        if (!editingActiveHost) disconnectLiveHost(previousHost, previousPhase)
        adoptHostSelection(storedDraft)
        setDraft(null)
        setMessage(editingActiveHost
          ? t('hostSavedDisconnected')
          : t('hostSaved'))
        return
      } catch (error) {
        setMessage(t('saveFailed', String(error)))
        return
      }
    }
    if (tailscaleKeyInputRef.current) tailscaleKeyInputRef.current.value = ''
    if (privateKeyPassphraseRef.current) privateKeyPassphraseRef.current.value = ''
    setHosts((items) => [...items.filter((h) => h.id !== draft.id), draft].sort((a, b) => a.label.localeCompare(b.label)))
    adoptHostSelection(draft)
    setDraft(null)
    setMessage(isDesktop()
      ? t('hostSavedReconnectHint')
      : t('previewConfigKeptInPage'))
  }

  const deleteSelected = async () => {
    if (!selected) return
    // Deleting cascades projects/actions/sessions/tunnels: confirm first.
    if (!window.confirm(t('confirmDeleteWorkstation', selected.label))) return
    if (isDesktop()) {
      try { await deleteHost(selected.id) } catch (error) { setMessage(t('deleteFailed', String(error))); return }
    }
    setHosts((items) => items.filter((h) => h.id !== selected.id))
    chooseHostId(null)
    setMessage(isDesktop() ? t('workstationDeleted') : t('previewRemovedFromPage'))
  }

  /** Adopt a host as the selected workspace. Every per-host surface is reset
   *  here so a selection can never inherit the previous host's panes,
   *  transfers, tunnels, projects, prompts or credential inputs. Callers that
   *  take over from a live session must disconnect it first. */
  const adoptHostSelection = (host: Host) => {
    chooseHostId(host.id)
    setFilesPath(host.default_remote_path || '/')
    setPhase('idle')
    setStateLabel(t('stateDisconnected'))
    setPanes([])
    setTransfers({})
    setFiles([])
    setFilesLoading(false)
    setSelectedRemote(null)
    setBridgeInfo(null)
    setTunnels([])
    setPreviewUrl(null)
    setTunnelPanelOpen(false)
    setProjects([])
    setActionsByProject({})
    setRuns([])
    setRunResult(null)
    setActionBusy(false)
    setProjectDraft(null)
    setActionDraft(null)
    setConfirmAction(null)
    lastHostRef.current = null
    setTmuxSessions([])
    setAgents([])
    setHerdrVersion(null)
    herdrMissingPolls.current = 0
    setNewTmuxName('')
    setHostKeyRequest(null)
    dismissKeyboardInteractive()
    if (passwordInputRef.current) passwordInputRef.current.value = ''
    setPromptPassword(false)
    setMessage('')
  }

  /** A previous host that is still live must be told to disconnect before the
   *  renderer stops tracking it, otherwise its session keeps running with no
   *  owner. A failure is surfaced instead of swallowed: the user has to know
   *  the old workstation may still hold an authenticated session. */
  const disconnectLiveHost = (host: Host | null, currentPhase: ConnectPhase) => {
    if (!host || !isDesktop()) return
    // React may not have committed the connecting phase yet. The native
    // request is already dispatched as soon as the gate tracks it.
    if (currentPhase !== 'ready' && currentPhase !== 'connecting' && !disconnectGate.isConnecting(host.id)) return
    // Register the outgoing operation synchronously before the new host is
    // selected, even though native disconnection is asynchronous.
    void disconnectGate.enqueueAfterConnect(host.id, () => disconnectHost(host.id)).catch((error) => {
      setMessage(t('disconnectFailed', host.label, String(error)))
    })
  }

  /** Switching hosts must tear down the previous session's UI state
   *  and its backend connection; otherwise the new host reuses stale
   *  pane ids, keeps stale transfers/tunnels and leaks the old session. */
  const onSelectHost = (host: Host) => {
    if (selectedId === host.id) return
    if (selected) disconnectLiveHost(selected, phase)
    adoptHostSelection(host)
  }

  /** First live pane id, or null when no terminal is open. Features that
   *  target "the terminal" use this so they keep working after pane 0 is
   *  closed (split panes can have any lowest id). */
  const firstPaneId = (): number | null => panes[0]?.id ?? null

  const onDisconnect = async () => {
    if (!selected) return
    recognitionRef.current?.abort?.()
    recognitionRef.current = null
    setMicListening(false)
    const isCurrent = hostScope.accepts(selected.id)
    const seq = ++connectSeq.current
    filesSeq.current += 1
    try {
      await disconnectGate.enqueueAfterConnect(selected.id, () => disconnectHost(selected.id))
    } catch (error) {
      if (isCurrent() && seq === connectSeq.current) setMessage(t('disconnectFailed', selected.label, String(error)))
      return
    }
    if (!isCurrent() || seq !== connectSeq.current) return
    setHostKeyRequest(null)
    dismissKeyboardInteractive()
    setBridgeInfo(null)
    setTunnels([])
    setPreviewUrl(null)
    setPanes([])
    setTransfers({})
    setFiles([])
    setPhase('idle')
    setStateLabel(t('stateDisconnected'))
    setMessage(t('disconnectedRemoteSessionsSurvive'))
  }

  const updateDraft = (update: (host: Host) => Host) => setDraft((value) => (value ? update(value) : value))

  const onTmuxAttach = (name: string) => {
    if (!selected) return
    // Session names are interpolated into a shell line; only accept the
    // same character set the server-side tmux_new whitelist enforces so
    // a malicious remote session name cannot inject shell metacharacters.
    if (!/^[A-Za-z0-9_.-]{1,64}$/.test(name)) {
      setMessage(t('tmuxUnsafeName'))
      return
    }
    const paneId = firstPaneId()
    if (paneId === null) {
      setMessage(t('tmuxNeedsTerminal'))
      return
    }
    void sendInput(selected.id, paneId, inputEncoder.encode('tmux attach -t ' + name + '\r'))
  }

  const onTmuxCreate = async () => {
    if (!selected || !newTmuxName.trim()) return
    const hostId = selected.id
    const name = newTmuxName.trim()
    const isCurrent = hostScope.accepts(hostId)
    try {
      await tmuxNew(hostId, name)
      if (!isCurrent()) return
      setNewTmuxName('')
      const sessions = await tmuxList(hostId)
      if (isCurrent()) setTmuxSessions(sessions)
    } catch (error) {
      if (isCurrent()) setMessage(t('tmuxCreateFailed', String(error)))
    }
  }

  const onTmuxKill = async (name: string) => {
    if (!selected) return
    const hostId = selected.id
    const isCurrent = hostScope.accepts(hostId)
    try {
      await tmuxKill(hostId, name)
      if (!isCurrent()) return
      const sessions = await tmuxList(hostId)
      if (isCurrent()) setTmuxSessions(sessions)
    } catch (error) {
      if (isCurrent()) setMessage(t('tmuxKillFailed', String(error)))
    }
  }

  const onHerdrAttach = () => {
    if (!selected) return
    const isCurrent = hostScope.accepts(selected.id)
    void herdrAttach(selected.id).catch((error) => { if (isCurrent()) setMessage(t('herdrLaunchFailed', String(error))) })
  }

  const onHerdrBridge = async () => {
    if (!selected) return
    const hostId = selected.id
    const isCurrent = hostScope.accepts(hostId)
    try {
      const info = await herdrBridge(hostId, 0)
      if (!isCurrent()) {
        // A bridge opened after a workstation switch must not leak its tunnel.
        await tunnelClose(info.tunnel.id).catch(() => {})
        await herdrBridgeStopById(hostId, info.bridge_id).catch(() => {})
        return
      }
      setBridgeInfo({ local: info.tunnel.local_addr, socket: info.remote_socket, tunnelId: info.tunnel.id, bridgeId: info.bridge_id })
      setMessage(t('herdrBridged', info.tunnel.local_addr))
    } catch (error) {
      if (isCurrent()) setMessage(t('bridgeFailed', String(error)))
    }
  }

  const onHerdrBridgeStop = async () => {
    if (!selected || !bridgeInfo) return
    const hostId = selected.id
    const bridge = bridgeInfo
    const isCurrent = hostScope.accepts(hostId)
    const errors: string[] = []
    // Both cleanups are attempted even if one fails, but never report
    // success until the SSH bridge and the local tunnel are both gone.
    try { await tunnelClose(bridge.tunnelId) } catch (error) { errors.push(String(error)) }
    try { await herdrBridgeStopById(hostId, bridge.bridgeId) } catch (error) { errors.push(String(error)) }
    if (!isCurrent()) return
    if (errors.length > 0) {
      setMessage(t('bridgeStopFailed', errors.join('; ')))
      return // Preserve identifiers so cleanup remains retryable.
    }
    setBridgeInfo(null)
    void tunnelList().then((items) => { if (isCurrent()) setTunnels(items.filter((item) => item.host_id === hostId)) }).catch(() => {})
    setMessage(t('herdrBridgeStopped'))
  }

  // ---- snippets ----
  useEffect(() => {
    if (!isDesktop()) return
    void snippetList().then(setSnippets).catch(() => {})
  }, [snippetsOpen])

  const onSnippetRun = (snippet: Snippet) => {
    if (!selected) return
    const paneId = firstPaneId()
    if (paneId === null) {
      setMessage(t('snippetNeedsTerminal'))
      return
    }
    void sendInput(selected.id, paneId, inputEncoder.encode(snippet.text + '\r')).catch(() => {})
    setSnippetsOpen(false)
  }

  const onSnippetSave = async () => {
    if (!snippetDraft) return
    try {
      await snippetSave(snippetDraft)
      setSnippets(await snippetList())
      setSnippetDraft(null)
    } catch (error) {
      setMessage(t('snippetSaveFailed', String(error)))
    }
  }

  const onSnippetDelete = async (id: string) => {
    try {
      await snippetDelete(id)
      setSnippets(await snippetList())
    } catch (error) {
      setMessage(t('snippetDeleteFailed', String(error)))
    }
  }

  // ---- workspace controls ----
  useEffect(() => {
    if (!isDesktop() || !selectedId || phase !== 'ready') return
    let active = true
    const isCurrent = hostScope.accepts(selectedId)
    const applyRuns = (items: Run[]) => { if (active && isCurrent()) setRuns(items) }
    void projectList(selectedId).then((items) => { if (active && isCurrent()) setProjects(items) }).catch(() => {})
    void runReconcile(selectedId)
      .then(() => active && isCurrent() ? runList(undefined, 50, selectedId) : null)
      .then((items) => { if (items) applyRuns(items) })
      .catch(() => {})
    if (activeTab === 'actions') void runList(undefined, 50, selectedId).then(applyRuns).catch(() => {})
    return () => { active = false }
  }, [selectedId, activeTab, phase, hostScope])

  const refreshActions = async (projectId: string, hostId = selectedIdRef.current) => {
    if (!hostId) return
    const isCurrent = hostScope.accepts(hostId)
    try {
      const actions = await actionList(projectId)
      if (isCurrent()) setActionsByProject((map) => ({ ...map, [projectId]: actions }))
    } catch { /* transient */ }
  }

  useEffect(() => {
    for (const project of projects) {
      if (project.host_id === selectedId) void refreshActions(project.id, project.host_id)
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [projects, selectedId])

  const onProjectSave = async () => {
    if (!projectDraft || !selectedId) return
    const hostId = selectedId
    const isCurrent = hostScope.accepts(hostId)
    try {
      await projectSave(projectDraft)
      if (!isCurrent()) return
      const updated = await projectList(hostId)
      if (!isCurrent()) return
      setProjects(updated)
      setProjectDraft(null)
    } catch (error) {
      if (isCurrent()) setMessage(t('projectSaveFailed', String(error)))
    }
  }

  const onActionSave = async () => {
    if (!actionDraft || !selectedId) return
    const hostId = selectedId
    const isCurrent = hostScope.accepts(hostId)
    try {
      const action = actionDraft.mode === 'Quick'
        ? actionDraft
        : { ...actionDraft, timeout_ms: null }
      await actionSave(action)
      if (!isCurrent()) return
      await refreshActions(action.project_id, hostId)
      if (isCurrent()) setActionDraft(null)
    } catch (error) {
      if (isCurrent()) setMessage(t('actionSaveFailed', String(error)))
    }
  }

  const onRunAction = async (action: Action) => {
    if (!selected) return
    // The backend independently recomputes the level. Review and Always
    // actions need the same explicit confirmation path as Dangerous actions.
    if (action.confirmation === 'Always' || action.danger_level !== 'Safe') {
      setConfirmAction(action)
      return
    }
    void executeAction(action, false)
  }

  const executeAction = async (action: Action, confirmed: boolean) => {
    if (!selected) return
    const hostId = selected.id
    const isCurrent = hostScope.accepts(hostId)
    setActionBusy(true)
    try {
      const outcome = await runAction(hostId, action, confirmed)
      if (!isCurrent()) return
      setRunResult(outcome)
      void runList(undefined, 50, hostId).then((items) => { if (isCurrent()) setRuns(items) }).catch(() => {})
      const resultMessage = outcome.disposition === 'Completed'
        ? (outcome.exit_code === 0
          ? t('actionCompleted')
          : t('actionFailedExitCode', String(outcome.exit_code ?? 'unknown')))
        : outcome.disposition === 'BackgroundStarted'
          ? t('backgroundTaskStarted')
          : t('commandSentToTerminal')
      setMessage(resultMessage + (outcome.output_bytes > 400 ? t('outputTruncatedSuffix') : ''))
    } catch (error) {
      if (isCurrent()) setMessage(t('actionFailed', String(error)))
    } finally {
      if (isCurrent()) setActionBusy(false)
    }
  }

  const onMicToggle = () => {
    if (micListening) {
      recognitionRef.current?.stop?.()
      setMicListening(false)
      return
    }
    const ownerHostId = selectedIdRef.current
    if (!ownerHostId || phaseRef.current !== 'ready') {
      setMessage(t('speechNeedsTerminal'))
      return
    }
    const isCurrent = hostScope.accepts(ownerHostId)
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const windowAny = window as any
    const Impl = windowAny.SpeechRecognition || windowAny.webkitSpeechRecognition
    if (!Impl) {
      setMessage(t('speechUnsupported'))
      return
    }
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const recognition = new Impl()
    recognition.lang = 'zh-CN'
    recognition.interimResults = false
    recognition.continuous = false
    recognition.onresult = (event: any) => {
      if (recognitionRef.current !== recognition) return
      const destination = voiceDestination(ownerHostId, isCurrent(), phaseRef.current === 'ready', panesRef.current[0]?.id ?? null)
      if (!destination) return
      const text = String(event.results?.[0]?.[0]?.transcript ?? '').trim()
      if (!text) return
      void sendInput(destination.hostId, destination.paneId, inputEncoder.encode(text))
        .catch((error) => { if (isCurrent()) setMessage(t('speechInputFailed', String(error))) })
      setMessage(t('speechInput', text))
    }
    const finish = () => {
      if (recognitionRef.current !== recognition) return
      recognitionRef.current = null
      setMicListening(false)
    }
    recognition.onend = finish
    recognition.onerror = finish
    recognitionRef.current = recognition
    try {
      recognition.start()
      setMicListening(true)
    } catch (error) {
      finish()
      setMessage(t('speechUnsupported') + ': ' + String(error))
    }
  }

  // ---- file panel ----
  const refreshFiles = useCallback(async () => {
    if (!selectedId || !isDesktop()) return
    const isCurrent = hostScope.accepts(selectedId)
    // Sequence guard: a slow response for an older path must not
    // overwrite the listing the user is currently looking at.
    const seq = ++filesSeq.current
    setFilesLoading(true)
    try {
      let listing = await sftpList(selectedId, filesPath)
      // Some SSH servers finish SFTP subsystem negotiation just after the
      // first successful request and can transiently return an empty root.
      // A Linux root directory cannot be genuinely empty in a usable host,
      // so retry that one ambiguous result before telling the user it is.
      if (filesPath === '/' && listing.length === 0 && seq === filesSeq.current && isCurrent()) {
        await new Promise((resolve) => window.setTimeout(resolve, 350))
        listing = await sftpList(selectedId, filesPath)
      }
      if (seq === filesSeq.current && isCurrent()) setFiles(listing)
    } catch (error) {
      if (seq === filesSeq.current && isCurrent()) {
        setFiles([])
        setMessage(t('fileListFailed', String(error)))
      }
    } finally {
      if (seq === filesSeq.current && isCurrent()) setFilesLoading(false)
    }
  }, [selectedId, filesPath, setMessage, t, hostScope])

  // Directory navigation refreshes the list without recreating the per-host
  // native transfer subscription on every path change.
  const refreshFilesRef = useRef(refreshFiles)
  refreshFilesRef.current = refreshFiles
  useEffect(() => {
    if (activeTab !== 'files' || phase !== 'ready' || !selectedId) return
    void refreshFiles()
  }, [activeTab, phase, selectedId, refreshFiles])

  useEffect(() => {
    if (activeTab !== 'files' || phase !== 'ready' || !selectedId) return
    const isCurrent = hostScope.accepts(selectedId)
    // Subscribe per host: switching hosts must tear down the old
    // subscription, otherwise stale transfer events from the previous
    // host keep updating this panel and the new host gets no events.
    return subscribeSftp(selectedId, (event) => {
      if (!isCurrent()) return
      if ('State' in event) {
        const { id, status } = event.State
        setTransfers((map) => ({ ...map, [id]: { ...(map[id] ?? { transferred: 0, total: null, speed: 0 }), status } }))
        // An upload that just finished changed the remote listing.
        if (status === 'Completed') {
          void refreshFilesRef.current()
        }
        // Terminal transfer entries auto-dismiss after a grace period so
        // long-lived sessions do not accumulate stale rows.
        if (['Completed', 'Failed', 'Cancelled'].includes(status)) {
          window.setTimeout(() => {
            if (!isCurrent()) return
            setTransfers((map) => {
              const next = { ...map }
              if (next[id] && ['Completed', 'Failed', 'Cancelled'].includes(next[id].status)) delete next[id]
              return next
            })
          }, 15000)
        }
      } else if ('Progress' in event) {
        const { id, progress } = event.Progress
        setTransfers((map) => ({ ...map, [id]: { ...(map[id] ?? { status: 'Transferring' }), transferred: progress.transferred, total: progress.total, speed: progress.speed_bps } }))
      } else if ('Failed' in event) {
        const { id, message } = event.Failed
        setTransfers((map) => ({ ...map, [id]: { ...(map[id] ?? { transferred: 0, total: null, speed: 0 }), status: 'Failed', message } }))
      }
    })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTab, phase, selectedId, hostScope])

  const onOpenRemote = (entry: RemoteFileMeta) => {
    if (entry.is_dir) {
      const base = filesPath === '/' ? '' : filesPath
      setFilesPath(base + '/' + entry.name)
      setSelectedRemote(null)
    } else {
      setSelectedRemote(filesPath === '/' ? '/' + entry.name : filesPath + '/' + entry.name)
    }
  }

  const onUploadClick = async () => {
    if (!selected) return
    const hostId = selected.id
    const remoteDirectory = filesPath
    const isCurrent = hostScope.accepts(hostId)
    const { open } = await import('@tauri-apps/plugin-dialog')
    const picked = await open({ multiple: true, directory: false })
    if (!isCurrent()) return
    const paths = Array.isArray(picked) ? picked : (picked ? [picked] : [])
    for (const localPath of paths) {
      if (!isCurrent()) return
      const name = localPath.split(/[\\/]/).pop() ?? 'file'
      const remote = remoteDirectory === '/' ? '/' + name : remoteDirectory + '/' + name
      try {
        await sftpUpload(hostId, localPath, remote)
      } catch (error) {
        if (isCurrent()) setMessage(t('uploadFailed', String(error)))
      }
    }
  }

  const pinCurrentFolder = async () => {
    if (!selected) return
    const updated = { ...selected, default_remote_path: filesPath }
    if (isDesktop()) {
      try {
        await saveHost(updated)
      } catch (error) {
        setMessage(t('pinFailed', String(error)))
        return
      }
    }
    setHosts((items) => items.map((host) => host.id === updated.id ? updated : host))
    setMessage(t('pinnedDefaultDir', filesPath, selected.label))
  }

  const onDownloadClick = async () => {
    if (!selected || !selectedRemote) return
    const hostId = selected.id
    const remotePath = selectedRemote
    const isCurrent = hostScope.accepts(hostId)
    const { save } = await import('@tauri-apps/plugin-dialog')
    const name = remotePath.split('/').pop() ?? 'download'
    const target = await save({ defaultPath: name })
    if (!target || !isCurrent()) return
    try {
      await sftpDownload(hostId, remotePath, target)
    } catch (error) {
      if (isCurrent()) setMessage(t('downloadFailed', String(error)))
    }
  }

  const formatSize = (bytes: number): string => {
    if (bytes < 1024) return bytes + ' B'
    if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + ' KiB'
    if (bytes < 1024 * 1024 * 1024) return (bytes / (1024 * 1024)).toFixed(1) + ' MiB'
    return (bytes / (1024 * 1024 * 1024)).toFixed(1) + ' GiB'
  }

  // ---- tunnels & preview ----
  useEffect(() => {
    if (!isDesktop() || phase !== 'ready' || !selectedId) return
    let active = true
    const isCurrent = hostScope.accepts(selectedId)
    const hostId = selectedId
    const poll = () => {
      void tunnelList().then((items) => {
        if (active && isCurrent()) setTunnels(items.filter((item) => item.host_id === hostId))
      }).catch(() => {})
    }
    poll()
    const timer = window.setInterval(poll, 5000)
    return () => { active = false; window.clearInterval(timer) }
  }, [phase, selectedId, hostScope])

  const onCreateTunnel = async () => {
    if (!selected) return
    const hostId = selected.id
    const isCurrent = hostScope.accepts(hostId)
    const remotePort = Number(tunnelRemotePort)
    if (!Number.isInteger(remotePort) || remotePort < 1 || remotePort > 65535) {
      setMessage(t('remotePortRange'))
      return
    }
    try {
      const local = tunnelLocal.trim() === '' ? 0 : Number(tunnelLocal)
      if (!Number.isInteger(local) || local < 0 || local > 65535) {
        setMessage(t('localPortRange'))
        return
      }
      const info = await tunnelOpen(hostId, local, tunnelRemoteHost.trim() || '127.0.0.1', remotePort)
      if (!isCurrent()) {
        await tunnelClose(info.id).catch(() => {})
        return
      }
      setTunnelLocal(String(info.local_addr.split(':')[1]))
      setMessage(t('tunnelEstablished', info.local_addr, info.remote_host, String(info.remote_port)))
      void tunnelList().then((items) => { if (isCurrent()) setTunnels(items.filter((item) => item.host_id === hostId)) }).catch(() => {})
    } catch (error) {
      if (isCurrent()) setMessage(t('tunnelCreateFailed', String(error)))
    }
  }

  const onCloseTunnel = async (id: string) => {
    const hostId = selectedIdRef.current
    if (!hostId) return
    const isCurrent = hostScope.accepts(hostId)
    try {
      await tunnelClose(id)
      if (!isCurrent()) return
      const items = await tunnelList()
      if (!isCurrent()) return
      setTunnels(items.filter((item) => item.host_id === hostId))
      setPreviewUrl((url) => {
        const closed = tunnels.find((tunnel) => tunnel.id === id)
        if (!closed || !url) return url
        try { return new URL(url).host === closed.local_addr ? null : url } catch { return url }
      })
    } catch (error) {
      if (isCurrent()) setMessage(t('tunnelCloseFailed', String(error)))
    }
  }

  const listeningTunnels = tunnels.filter((tunnel) => tunnel.state === 'Listening')

  return (
    <div className={'shell' + (terminalFocusMode ? ' terminal-focus-mode' : '')}>
      <aside className="sidebar">
        <div className="brand"><span className="brand-mark" /><span className="brand-name">kodework<em>.</em></span><span className="brand-meta">{t('remoteWorkbench')}</span></div>
        <div className="section-label">{t('workstations')} <button aria-label={t('addWorkstationShort')} onClick={() => setDraft(newHost())}><Icon name="plus" size={13} /></button></div>
        {hosts.length === 0 && <div className="empty-nav">{t('noWorkstationsConfigured')}</div>}
        {hosts.map((host) => (
          <button
            className={'nav-row ' + (selectedId === host.id ? 'selected' : '')}
            key={host.id}
            onClick={() => onSelectHost(host)}
          >
            <span className={'dot ' + (phase === 'ready' && selectedId === host.id ? 'online' : 'offline')} />
            <span>{host.label}</span>
            <small>{host.tailscale?.enabled ? 'Tailscale' : t('manualAddress')}</small>
          </button>
        ))}
        <div className="sidebar-footer">
          <div className="connection-pill">
            <span className={'dot ' + (phase === 'ready' ? 'online' : 'offline')} />
            {stateLabel || t('stateDisconnected')} · {phase === 'ready' && selected ? selected.label : t('noSession')}
          </div>
          <div className="sidebar-actions">
            <button className="settings" onClick={() => setSnippetsOpen(true)}><Icon name="zap" size={14} />{t('snippets')}</button>
            <button className="settings" onClick={() => { setSettingsOpen(true); void autostartStatus().then(setAutoStart).catch(() => {}) }}><Icon name="gear" size={14} />{t('settings')}</button>
          </div>
        </div>
      </aside>

      <main className="main">
        <WorkspaceHeader language={language} selected={selected} address={address} phase={phase} onConnect={onConnectClick} onDisconnect={() => { void onDisconnect() }} onDelete={() => { void deleteSelected() }} onTunnel={() => setTunnelPanelOpen(true)} stateLabel={stateLabel || t('stateDisconnected')} onEdit={() => { if (selected) setDraft(structuredClone(selected)) }} />

        <div className="workspace-tabs">
          <button className={activeTab === 'terminal' ? 'active' : ''} onClick={() => setActiveTab('terminal')}><Icon name="terminal" size={13} />{t('terminal')}</button>
          <button className={activeTab === 'local' ? 'active' : ''} onClick={() => setActiveTab('local')}><Icon name="computer" size={13} />{t('local')}</button>
          <button className={activeTab === 'files' ? 'active' : ''} onClick={() => setActiveTab('files')}><Icon name="folder" size={13} />{t('files')}</button>
          <button className={activeTab === 'preview' ? 'active' : ''} onClick={() => setActiveTab('preview')} disabled={listeningTunnels.length === 0 && !previewUrl} title={listeningTunnels.length === 0 && !previewUrl ? t('previewNeedsTunnel') : undefined}><Icon name="globe" size={13} />{t('preview')}</button>
          <button className={activeTab === 'actions' ? 'active' : ''} onClick={() => setActiveTab('actions')}><Icon name="activity" size={13} />{t('activity')}</button>
          <span className="tmux">
            {selected?.tailscale?.enabled ? t('tailscaleConfigured') : t('addressCandidatesPending')} · {selected ? selected.default_runtime.toLowerCase() : t('notConnected')}
          </span>
        </div>

        <div className="main-area">
          {activeTab === 'actions' ? (
            <section className="terminal-card files-card">
              <div className="terminal-head">
                <span>{t('projectsAndActions')}</span>
                <span className="terminal-tools">Quick · Interactive · Background</span>
              </div>
              <div className="files-body">
                {projects.length === 0 && <div className="runtime-empty">{t('noProjectsYet')}</div>}
                {projects.map((project) => (
                  <div key={project.id} style={{ marginBottom: 10 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '6px 4px' }}>
                      <Icon name="folder" size={12} />
                      <span style={{ fontWeight: 600, fontSize: 13 }}>{project.name}</span>
                      <span className="tunnel-remote">{project.remote_cwd}</span>
                      <span style={{ marginLeft: 'auto', display: 'flex', gap: 6 }}>
                        <button className="mini" onClick={() => setProjectDraft({ ...project })}>{t('edit')}</button>
                        <button className="mini danger" onClick={() => void projectDelete(project.id).then(() => setProjects((items) => items.filter((p) => p.id !== project.id))).catch((e) => setMessage(t('deleteFailed', String(e))))}>{t('delete')}</button>
                        <button className="mini" onClick={() => setActionDraft({ id: crypto.randomUUID(), project_id: project.id, name: '', command: '', mode: 'Quick', cwd: project.remote_cwd, timeout_ms: 60000, danger_level: 'Safe', confirmation: 'OnDangerous', env: {} })}>{t('addAction')}</button>
                      </span>
                    </div>
                    {(actionsByProject[project.id] ?? []).map((action) => (
                      <div className="tunnel-row" key={action.id} style={{ paddingLeft: 20 }}>
                        <span style={{ fontWeight: 600, flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{action.name}</span>
                        <span className="tunnel-state" style={action.danger_level === 'Dangerous' ? { color: 'var(--danger)' } : {}}>{action.danger_level}</span>
                        <span className="tunnel-conns">{action.mode}</span>
                        <button className={'mini' + (action.danger_level === 'Dangerous' ? ' danger' : '')} disabled={actionBusy} onClick={() => void onRunAction(action)}>{actionBusy ? <Icon name="power" size={10} /> : <Icon name="play" size={10} />}{actionBusy ? t('runActionInProgress') : t('runAction')}</button>
                        <button className="mini" onClick={() => setActionDraft({ ...action })}>{t('edit')}</button>
                        <button className="mini danger" onClick={() => void actionDelete(action.id).then(() => refreshActions(project.id)).catch((e) => setMessage(t('deleteFailed', String(e))))}><Icon name="trash" size={10} />{t('delete')}</button>
                      </div>
                    ))}
                  </div>
                ))}
                {runResult && (
                  <div style={{ marginTop: 8, padding: 10, background: 'var(--bg-inset)', border: '1px solid var(--line)', borderRadius: 5, fontFamily: 'var(--mono)', fontSize: 11, whiteSpace: 'pre-wrap', maxHeight: 160, overflowY: 'auto' }}>
                    {runResult.stdout_preview || t('noOutput')}
                    {runResult.stderr_preview && '\n[stderr] ' + runResult.stderr_preview}
                  </div>
                )}
                <div style={{ marginTop: 14, borderTop: '1px solid var(--line)', paddingTop: 8 }}>
                  <div className="runtime-title"><span>{t('runHistory')}</span><small>{t('runCount', String(runs.length))}</small></div>
                  {runs.length === 0 ? <div className="runtime-empty">{t('noRunHistory')}</div> : runs.slice(0, 12).map((run) => (
                    <div className="tunnel-row" key={run.id} style={{ paddingLeft: 4 }}>
                      <span className="tunnel-state">{run.status}</span>
                      <span className="tunnel-conns">{t('exitLabel', run.exit_code === null || run.exit_code === undefined ? '—' : String(run.exit_code))}</span>
                      <span className="tunnel-remote">{run.remote_session_ref ?? `${run.output_bytes} bytes`}</span>
                    </div>
                  ))}
                </div>
              </div>
              <div className="files-toolbar" style={{ borderTop: '1px solid var(--line)', borderBottom: 'none' }}>
                <button className="mini" onClick={() => setProjectDraft({ id: crypto.randomUUID(), host_id: selectedId ?? '', name: '', remote_cwd: '~', preferred_runtime: selected?.default_runtime ?? 'Tmux' })}><Icon name="plus" size={11} />{t('newProject')}</button>
                {runResult && <button className="mini" onClick={() => setRunResult(null)}>{t('clearOutput')}</button>}
              </div>
            </section>
          ) : activeTab === 'preview' ? (
            <section className="preview-card">
              <div className="preview-head">
                <Icon name="globe" size={12} />
                <span>{t('webPreview')}</span>
                {previewUrl && <span>{previewUrl}</span>}
                {listeningTunnels.length > 0 && (
                  <select
                    style={{ marginLeft: 'auto', background: 'var(--bg-inset)', border: '1px solid var(--line-strong)', borderRadius: 4, padding: '3px 6px', fontSize: 11, color: 'var(--text)' }}
                    value={previewUrl ?? ''}
                    onChange={(event) => setPreviewUrl(event.target.value || null)}
                  >
                    <option value="">{t('selectTunnel')}</option>
                    {listeningTunnels.map((tunnel) => (
                      <option key={tunnel.id} value={"http://" + tunnel.local_addr}>
                        {tunnel.local_addr} → {tunnel.remote_host}:{tunnel.remote_port}
                      </option>
                    ))}
                  </select>
                )}
              </div>
              <div className="preview-body">
                {previewUrl ? (
                  <iframe title="web-preview" src={previewUrl} sandbox="allow-scripts allow-forms allow-same-origin" />
                ) : (
                  <div className="preview-empty">
                    <Icon name="eye" size={34} />
                    <div>{t('previewEmptyHint')}</div>
                  </div>
                )}
              </div>
            </section>
          ) : activeTab === 'files' && !(phase === 'ready' && selected) ? (
            <section className="terminal-card">
              <div className="terminal-empty">
                <div className="empty-symbol"><Icon name="folder" size={40} /></div>
                <h2>{t('filesNeedConnection')}</h2>
                <p>{t('filesSftpHint')}</p>
              </div>
            </section>
          ) : activeTab === 'files' && phase === 'ready' && selected ? (
            <FilesPanel
              t={t}
              currentPath={filesPath}
              entries={files}
              loading={filesLoading}
              selectedRemote={selectedRemote}
              transfers={transfers}
              formatSize={formatSize}
              onPathChange={(path) => { setSelectedRemote(null); setFilesPath(path) }}
              onOpen={onOpenRemote}
              onRefresh={() => { void refreshFiles() }}
              onUpload={() => { void onUploadClick() }}
              onDownload={() => { void onDownloadClick() }}
              pinnedPath={selected.default_remote_path || '/'}
              pinned={selected.default_remote_path === filesPath}
              onPinCurrentPath={() => { void pinCurrentFolder() }}
              onGoPinnedPath={() => { setSelectedRemote(null); setFilesPath(selected.default_remote_path || '/') }}
              onYazi={() => { void yaziAttach(selected.id).catch((error) => setMessage(t('yaziLaunchFailed', String(error)))) }}
              onPauseTransfer={(id) => { void sftpPause(selected.id, id).catch(() => {}) }}
              onResumeTransfer={(id) => { void sftpResume(selected.id, id).catch(() => {}) }}
              onCancelTransfer={(id) => { void sftpCancel(selected.id, id).catch(() => {}) }}
              onDismissTransfer={(id) => setTransfers((map) => { const next = { ...map }; delete next[id]; return next })}
            />
          ) : null}
          <TerminalWorkspace
            visible={activeTab === 'terminal'} phase={phase} stateLabel={stateLabel || t('stateDisconnected')} selected={selected}
            panes={panes} splitDir={splitDir} micListening={micListening} runtimeOpen={runtimeOpen}
            focusMode={terminalFocusMode} onMicToggle={onMicToggle} onSplit={(direction) => { void onSplit(direction) }}
            onToggleRuntime={() => setRuntimeOpen((open) => !open)} onToggleFocus={() => setTerminalFocusMode((active) => !active)}
            onClosePane={onClosePane} onPasteStatus={setMessage} language={language}
          />
          <LocalTerminalWorkspace language={language} visible={activeTab === 'local'} onStatus={setMessage} />
          {phase === 'ready' && selected && activeTab === 'terminal' && runtimeOpen && (
            <RuntimePanel
              t={t}
              herdrVersion={herdrVersion} herdrMissing={herdrMissing} herdrError={herdrError} agents={agents}
              bridgeInfo={bridgeInfo ? { local: bridgeInfo.local, socket: bridgeInfo.socket } : null}
              tmuxSessions={tmuxSessions} newTmuxName={newTmuxName} onNewTmuxName={setNewTmuxName}
              onHerdrBridge={() => { void onHerdrBridge() }} onHerdrBridgeStop={() => { void onHerdrBridgeStop() }} onHerdrAttach={onHerdrAttach}
              onTmuxAttach={onTmuxAttach} onTmuxKill={(name) => { void onTmuxKill(name) }} onTmuxCreate={() => { void onTmuxCreate() }}
            />
          )}
        </div>

        <footer className="statusbar">
          <span className="status-security"><Icon name="check" size={12} />{t('localMetadataSafe')}</span>
          <span className={messageIsError ? 'status-message error' : 'status-message'}>{message || t('ready')}</span>
          <span>{isDesktop() ? 'Desktop' : 'Preview'} · v{__APP_VERSION__}</span>
        </footer>
      </main>
      {draft && (
        <HostEditor
          draft={draft} language={language} tailscaleComponents={tailscaleComponents} tailscaleKeyInputRef={tailscaleKeyInputRef}
          privateKeyPassphraseRef={privateKeyPassphraseRef} updateDraft={updateDraft} onClose={() => setDraft(null)}
          onSave={() => { void saveDraft() }} onMessage={setMessage}
        />
      )}

      {promptPassword && selected && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="password-dialog-title">
          <form className="host-modal" onSubmit={(event) => {
            event.preventDefault()
            const passwordValue = passwordInputRef.current?.value ?? ''
            if (passwordInputRef.current) passwordInputRef.current.value = ''
            if (rememberPassword) {
              const isCurrent = hostScope.accepts(selected.id)
              const seq = connectSeq.current
              void saveHostPassword(selected, passwordValue)
                .then((storedHost) => {
                  setHosts((items) => items.map((item) => item.id === storedHost.id ? storedHost : item))
                  if (isCurrent() && seq === connectSeq.current) return runConnect(storedHost)
                })
                .catch((error) => {
                  if (isCurrent() && seq === connectSeq.current) setMessage(t('saveCredentialFailed', String(error)))
                })
            } else {
              void runConnect(selected, passwordValue)
            }
          }}>
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowAuthentication')}</div><h2 id="password-dialog-title">{t('connectTo', selected.label)}</h2></div>
              <button type="button" className="ghost" onClick={() => {
                if (passwordInputRef.current) passwordInputRef.current.value = ''
                setPromptPassword(false)
                setRememberPassword(false)
                setPhase('idle')
                setStateLabel(t('stateDisconnected'))
              }}>{t('cancel')}</button>
            </div>
            <label>{selected.auth_mode === 'PublicKey' ? t('passphraseLabel') : t('passwordLabel')}
              <input ref={passwordInputRef} type="password" autoComplete="off" autoFocus />
            </label>
            <label className="toggle-row">
              <input type="checkbox" checked={rememberPassword} onChange={(event) => setRememberPassword(event.target.checked)} />
              {t('saveInKeyring', selected.auth_mode === 'PublicKey' ? t('passphraseWord') : t('passwordWord'))}
            </label>
            <p className="modal-note">{t('credentialIpcNote')}</p>
            <button className="primary modal-submit" type="submit">{t('connect')}</button>
          </form>
        </div>
      )}

      {projectDraft && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="project-dialog-title">
          <div className="host-modal">
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowProject')}</div><h2 id="project-dialog-title">{t('editProject')}</h2></div>
              <button type="button" className="ghost" onClick={() => setProjectDraft(null)}>{t('close')}</button>
            </div>
            <label>{t('nameLabel')}
              <input value={projectDraft.name} onChange={(e) => setProjectDraft({ ...projectDraft, name: e.target.value })} autoFocus />
            </label>
            <label>{t('remoteDirectory')}
              <input value={projectDraft.remote_cwd} onChange={(e) => setProjectDraft({ ...projectDraft, remote_cwd: e.target.value })} placeholder="~/projects/foo" />
            </label>
            <div className="modal-actions">
              <button className="ghost" onClick={() => setProjectDraft(null)}>{t('cancel')}</button>
              <button className="primary" onClick={() => void onProjectSave()}>{t('save')}</button>
            </div>
          </div>
        </div>
      )}

      {actionDraft && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="action-dialog-title">
          <div className="host-modal">
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowAction')}</div><h2 id="action-dialog-title">{t('editAction')}</h2></div>
              <button type="button" className="ghost" onClick={() => setActionDraft(null)}>{t('close')}</button>
            </div>
            <label>{t('nameLabel')}
              <input value={actionDraft.name} onChange={(e) => setActionDraft({ ...actionDraft, name: e.target.value })} autoFocus />
            </label>
            <label>{t('commandLabel')}
              <textarea
                rows={3}
                value={actionDraft.command}
                onChange={(e) => setActionDraft({ ...actionDraft, command: e.target.value })}
                style={{ background: 'var(--bg-inset)', border: '1px solid var(--line-strong)', borderRadius: 4, padding: '7px 9px', fontSize: 12, fontFamily: 'var(--mono)', color: 'var(--text)', resize: 'vertical' }}
              />
            </label>
            <div className="form-row">
              <label>{t('modeLabel')}
                <select value={actionDraft.mode} onChange={(e) => {
                  const mode = e.target.value as Action['mode']
                  setActionDraft({ ...actionDraft, mode, timeout_ms: mode === 'Quick' ? actionDraft.timeout_ms : null })
                }}>
                  <option value="Quick">{t('modeQuick')}</option>
                  <option value="Interactive">{t('modeInteractive')}</option>
                  <option value="Background">{t('modeBackground')}</option>
                </select>
              </label>
              <label>{t('dangerLevel')}
                <select value={actionDraft.danger_level} disabled>
                  <option value="Safe">{t('dangerSafe')}</option>
                  <option value="Review">{t('dangerReview')}</option>
                  <option value="Dangerous">{t('dangerDangerous')}</option>
                </select>
                <span className="modal-note">{t('dangerAutoNote')}</span>
              </label>
            </div>
            <label>{t('timeoutLabel')}
              <input
                type="number"
                disabled={actionDraft.mode !== 'Quick'}
                value={actionDraft.mode === 'Quick' ? actionDraft.timeout_ms ?? '' : ''}
                onChange={(e) => setActionDraft({ ...actionDraft, timeout_ms: e.target.value ? Number(e.target.value) : null })}
              />
              {actionDraft.mode !== 'Quick' && <span className="modal-note">{t('noLocalTimeoutNote')}</span>}
            </label>
            <div className="modal-actions">
              <button className="ghost" onClick={() => setActionDraft(null)}>{t('cancel')}</button>
              <button className="primary" onClick={() => void onActionSave()}>{t('save')}</button>
            </div>
          </div>
        </div>
      )}

      {confirmAction && selected && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="confirm-action-dialog-title">
          <div className="host-modal">
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowConfirm')}</div><h2 id="confirm-action-dialog-title">{t('confirmRunAction')}</h2></div>
            </div>
            <p className="modal-note">{t('actionWillRun', confirmAction.name, confirmAction.danger_level)}</p>
            <code className="fingerprint">{confirmAction.command}</code>
            <div className="modal-actions">
              <button className="ghost" onClick={() => setConfirmAction(null)}>{t('cancel')}</button>
              <button className="primary" style={{ background: 'var(--danger)' }} onClick={() => { const action = confirmAction; setConfirmAction(null); void executeAction(action, true) }}>{t('confirmExecute')}</button>
            </div>
          </div>
        </div>
      )}

      {snippetsOpen && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="snippets-dialog-title">
          <div className="host-modal">
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowSnippets')}</div><h2 id="snippets-dialog-title">{t('commandSnippets')}</h2></div>
              <button type="button" className="ghost" onClick={() => setSnippetsOpen(false)}>{t('close')}</button>
            </div>
            {snippetDraft ? (
              <>
              <label>{t('nameLabel')}
                <input value={snippetDraft.name} onChange={(e) => setSnippetDraft({ ...snippetDraft, name: e.target.value })} autoFocus onKeyDown={(e) => { if (e.key === 'Enter') void onSnippetSave() }} />
              </label>
              <label>{t('commandContent')}
                <textarea
                  rows={4}
                  value={snippetDraft.text}
                  onChange={(e) => setSnippetDraft({ ...snippetDraft, text: e.target.value })}
                  style={{ background: 'var(--bg-inset)', border: '1px solid var(--line-strong)', borderRadius: 4, padding: '7px 9px', fontSize: 12, fontFamily: 'var(--mono)', color: 'var(--text)', resize: 'vertical' }}
                />
              </label>
              <div className="modal-actions">
                <button className="ghost" onClick={() => setSnippetDraft(null)}>{t('cancel')}</button>
                <button className="primary" onClick={() => void onSnippetSave()}>{t('save')}</button>
              </div>
              </>
            ) : (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6, maxHeight: 320, overflowY: 'auto' }}>
                {snippets.length === 0 && <div className="runtime-empty">{t('noSnippetsYet')}</div>}
                {snippets.map((snippet) => (
                  <div className="tunnel-row" key={snippet.id}>
                    <span style={{ fontWeight: 600, flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{snippet.name}</span>
                    <span className="tunnel-remote">{t('charCount', String(snippet.text.length))}</span>
                    <button className="mini" onClick={() => onSnippetRun(snippet)}><Icon name="play" size={10} />{t('execute')}</button>
                    <button className="mini" onClick={() => setSnippetDraft({ ...snippet })}><Icon name="gear" size={10} />{t('edit')}</button>
                    <button className="mini danger" onClick={() => void onSnippetDelete(snippet.id)}><Icon name="trash" size={10} />{t('delete')}</button>
                  </div>
                ))}
              </div>
            )}
            {!snippetDraft && (
              <button className="primary modal-submit" onClick={() => setSnippetDraft({ id: crypto.randomUUID(), name: '', text: '', sort_order: 0 })}><Icon name="plus" size={12} />{t('newSnippet')}</button>
            )}
          </div>
        </div>
      )}

      {tunnelPanelOpen && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="tunnels-dialog-title">
          <div className="host-modal">
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowPortForwarding')}</div><h2 id="tunnels-dialog-title">{t('sshTunnels')}</h2></div>
              <button type="button" className="ghost" onClick={() => setTunnelPanelOpen(false)}>{t('close')}</button>
            </div>
            <div className="tunnel-form">
              <label>{t('localPort')}<span className="modal-note">{t('autoAssignWhenEmpty')}</span>
                <input value={tunnelLocal} onChange={(e) => setTunnelLocal(e.target.value)} placeholder="0" />
              </label>
              <label>{t('remoteHost')}
                <input value={tunnelRemoteHost} onChange={(e) => setTunnelRemoteHost(e.target.value)} placeholder="127.0.0.1" />
              </label>
              <label>{t('remotePort')}
                <input value={tunnelRemotePort} onChange={(e) => setTunnelRemotePort(e.target.value)} placeholder="3000" />
              </label>
              <button className="primary" onClick={() => void onCreateTunnel()}><Icon name="plus" size={12} />{t('establish')}</button>
            </div>
            <div className="modal-note" style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
              {t('tunnelLoopbackNote')}
            </div>
            {tunnels.length === 0 ? (
              <div className="runtime-empty">{t('noTunnels')}</div>
            ) : tunnels.map((tunnel) => (
              <div className="tunnel-row" key={tunnel.id}>
                <span className={"tunnel-state " + tunnel.state.toLowerCase()}>{tunnel.state}</span>
                <span className="tunnel-local">{tunnel.local_addr}</span>
                <span className="tunnel-remote">→ {tunnel.remote_host}:{tunnel.remote_port}</span>
                <span className="tunnel-conns">{t('connectionCount', String(tunnel.active_connections))}</span>
                {tunnel.state === 'Listening' && (
                  <button className="mini" onClick={() => { setPreviewUrl("http://" + tunnel.local_addr); setActiveTab('preview'); setTunnelPanelOpen(false) }}><Icon name="eye" size={10} />{t('tunnelPreview')}</button>
                )}
                <button className="mini danger" onClick={() => void onCloseTunnel(tunnel.id)}><Icon name="close" size={10} />{t('close')}</button>
              </div>
            ))}
          </div>
        </div>
      )}

      {settingsOpen && (
        <SettingsPanel
          autoStart={autoStart} updateCheck={updateCheck} updateBusy={updateBusy} version={__APP_VERSION__} theme={theme} onThemeChange={onThemeChange} language={language} onLanguageChange={onLanguageChange}
          onClose={() => setSettingsOpen(false)}
          onAutoStart={(enabled) => { setAutoStart(enabled); void setAutostart(enabled).then(setAutoStart).catch((error) => setMessage(t('autostartFailed', String(error)))) }}
          onCheck={() => { setUpdateBusy(true); void checkForUpdates().then(setUpdateCheck).catch((error) => setUpdateCheck({ status: 'error', error: String(error) })).finally(() => setUpdateBusy(false)) }}
          onInstall={() => { setUpdateBusy(true); void installUpdate().then((result) => { if (result.ok) { setUpdateCheck({ status: 'up-to-date' }); setMessage(t('updateInstalled')) } else { setUpdateCheck({ status: 'error', error: result.error === 'desktop-only' ? t('updateDesktopOnly') : (result.error ?? t('installFailed')) }) } }).finally(() => setUpdateBusy(false)) }}
        />
      )}

      {needsLanguagePrompt && <LanguagePrompt language={language} onChoose={onLanguageChange} />}


      {keyboardInteractiveRequest && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="keyboard-interactive-dialog-title">
          <form className="host-modal" onSubmit={(event) => { event.preventDefault(); void onKeyboardInteractiveAnswer() }}>
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowKeyboardInteractive')}</div><h2 id="keyboard-interactive-dialog-title">{keyboardInteractiveRequest.name || t('serverAuth')}</h2></div>
            </div>
            {keyboardInteractiveRequest.instructions && <p className="modal-note">{keyboardInteractiveRequest.instructions}</p>}
            {keyboardInteractiveRequest.prompts.map((prompt, index) => (
              <label key={`${keyboardInteractiveRequest.request_id}-${index}`}>{prompt.prompt || t('responseLabel', String(index + 1))}
                <input
                  ref={(element) => { if (element) keyboardInteractiveInputs.current[index] = element }}
                  type={prompt.echo ? 'text' : 'password'}
                  autoComplete="off"
                  spellCheck={false}
                  autoFocus={index === 0}
                />
              </label>
            ))}
            <p className="modal-note">{t('keyboardInteractiveNote')}</p>
            <div className="modal-actions">
              <button className="primary" type="submit">{t('submitAuth')}</button>
            </div>
          </form>
        </div>
      )}

      {hostKeyRequest && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-labelledby="host-key-dialog-title">
          <div className="host-modal">
            <div className="modal-head">
              <div><div className="eyebrow">{t('eyebrowHostKeyVerification')}</div><h2 id="host-key-dialog-title">{t('confirmHostKey')}</h2></div>
            </div>
            <p className="fingerprint-label">{t('hostKeyFingerprint', hostKeyRequest.info.hostname, String(hostKeyRequest.info.port))}</p>
            <code className="fingerprint">{hostKeyRequest.info.fingerprint}</code>
            <p className="modal-note">{t('hostKeyAlgorithmNote', hostKeyRequest.info.algorithm)}</p>
            <div className="modal-actions">
              <button className="ghost" onClick={() => void onHostKeyDecision('reject')}>{t('rejectKey')}</button>
              <button className="ghost" onClick={() => void onHostKeyDecision('trust_once')}>{t('trustOnce')}</button>
              <button className="primary" onClick={() => void onHostKeyDecision('trust_and_save')}>{t('trustAndSave')}</button>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
