import { invoke } from '@tauri-apps/api/core'
import { subscribeChannel } from './channel'

export type AddressKind = 'Lan' | 'Tailscale' | 'Public' | 'JumpHost' | 'Manual'
export type RuntimeKind = 'Tmux' | 'Herdr' | 'PlainShell'
export type AuthenticationMode = 'Password' | 'PublicKey' | 'SshAgent' | 'KeyboardInteractive'
export type ConnectionState =
  | 'Disconnected' | 'ResolvingAddress' | 'Connecting' | 'VerifyingHostKey'
  | 'Authenticating' | 'WaitingForCredential' | 'Ready' | 'Reconnecting' | 'Failed'

export type ConnectionRuntimeSnapshot = {
  state: ConnectionState
  generation: number
}

export type ConnectError = {
  kind: 'Network' | 'Timeout' | 'Tailscale' | 'Authentication' | 'CredentialRequired' | 'HostKey' | 'InvalidConfiguration' | 'Cancelled' | 'Protocol' | 'Internal'
  detail: string
}

export function asConnectError(error: unknown): ConnectError | null {
  if (typeof error === 'object' && error !== null) {
    const candidate = error as Partial<ConnectError>
    if (typeof candidate.kind === 'string' && typeof candidate.detail === 'string') return candidate as ConnectError
  }
  if (typeof error === 'string' && error.startsWith('{')) {
    try { return asConnectError(JSON.parse(error)) } catch { /* preserve raw diagnostic */ }
  }
  return null
}

export type HostAddress = {
  id: string
  kind: AddressKind
  hostname_or_ip: string
  port: number
  priority: number
  enabled: boolean
}

export type TailscaleConfig = {
  enabled: boolean
  mode: 'Disabled' | 'SystemDaemon' | 'EmbeddedUserspace'
  device_name: string | null
  auth_key_ref: { provider: string; opaque_id: string } | null
  state_dir: string | null
}

export type Host = {
  id: string
  label: string
  username: string
  port: number
  auth_ref: { provider: string; opaque_id: string } | null
  auth_mode: AuthenticationMode
  private_key_path: string | null
  default_remote_path: string
  jump: {
    hostname: string
    port: number
    username: string
    auth_ref?: { provider: string; opaque_id: string } | null
    auth_mode?: AuthenticationMode
    private_key_path?: string | null
  } | null
  addresses: HostAddress[]
  tailscale: TailscaleConfig | null
  default_runtime: RuntimeKind
}

export type HostKeyRequest = {
  request_id: number
  owner_host_id: string | null
  connection_generation: number
  info: {
    hostname: string
    port: number
    algorithm: string
    fingerprint: string
    key_blob_base64: string
  }
}
export type KeyboardInteractiveRequest = {
  request_id: number
  owner_host_id: string | null
  connection_generation: number
  name: string
  instructions: string
  prompts: { prompt: string; echo: boolean }[]
}

export const listHosts = () => invoke<Host[]>('list_hosts')
export const saveHost = (host: Host) => invoke<void>('save_host', { host })
export const saveHostPassword = (host: Host, password: string) =>
  invoke<Host>('save_host_password', { host, password })
export const deleteHost = (hostId: string) => invoke<boolean>('delete_host', { hostId })
export const connectHost = (host: Host, password?: string) =>
  invoke<string>('connect_host', { host, password: password ?? null })
export const prepareHostNetwork = (hostId: string) =>
  invoke<void>('prepare_host_network', { hostId })
export const tailscaleStatus = (hostId?: string) =>
  invoke<unknown>('tailscale_status', { hostId: hostId ?? null })
export type TailscaleRuntimeInfo = {
  cli_available: boolean
  daemon_available: boolean
  bundled: boolean
  bundled_version: string
}
export const tailscaleRuntimeInfo = () => invoke<TailscaleRuntimeInfo>('tailscale_runtime_info')
export const saveTailscaleAuthKey = (hostId: string, authKey: string) =>
  invoke<Host>('save_tailscale_auth_key', { hostId, authKey })
export const disconnectHost = (hostId: string) => invoke<void>('disconnect_host', { hostId })

export const sessionState = (hostId: string) => invoke<ConnectionState>('session_state', { hostId })
export const subscribeSessionRuntime = (hostId: string, onEvent: (snapshot: ConnectionRuntimeSnapshot) => void): (() => void) =>
  subscribeChannel('session_runtime_subscribe', { hostId }, onEvent)
export const pendingHostKeyRequests = (hostId: string) => invoke<HostKeyRequest[]>('pending_host_key_requests', { hostId })
export const answerHostKey = (hostId: string, requestId: number, decision: 'trust_once' | 'trust_and_save' | 'reject') =>
  invoke<boolean>('answer_host_key', { hostId, requestId, decision })
export const pendingKeyboardInteractiveRequests = (hostId: string) =>
  invoke<KeyboardInteractiveRequest[]>('pending_keyboard_interactive_requests', { hostId })
export const answerKeyboardInteractive = (hostId: string, requestId: number, responses: string[]) =>
  invoke<boolean>('answer_keyboard_interactive', { hostId, requestId, responses })
