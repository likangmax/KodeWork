import { invoke } from '@tauri-apps/api/core'
import { subscribeChannel } from './channel'

export type SessionEvent =
  | { Data: { channel: number; bytes: number[] } }
  | { ExtendedData: { channel: number; ext: number; bytes: number[] } }
  | { ExitStatus: { channel: number; status: number } }
  | { ExitSignal: { channel: number; signal: string } }
  | { ChannelClosed: { channel: number } }
  | { AuthBanner: string }
  | { Disconnected: { description: string } }
  | { Error: { description: string } }

export type LocalTerminalKind = 'power_shell' | 'command_prompt' | 'wsl' | 'posix_shell'
export type LocalTerminalDescriptor = { id: number; kind: LocalTerminalKind; label: string }
export type LocalTerminalCapabilities = {
  powershell: boolean
  command_prompt: boolean
  wsl: boolean
  wsl_distributions: string[]
  posix_shell: boolean
}
export type LocalTerminalEvent =
  | { kind: 'data'; bytes: number[] }
  | { kind: 'exited'; code: number | null }
  | { kind: 'error'; message: string }

export const localTerminalCapabilities = () => invoke<LocalTerminalCapabilities>('local_terminal_capabilities')
export const localTerminalOpen = (kind: LocalTerminalKind, distribution?: string) =>
  invoke<LocalTerminalDescriptor>('local_terminal_open', { kind, distribution: distribution ?? null, cols: 80, rows: 24 })
export const localTerminalWrite = (id: number, data: Uint8Array) =>
  invoke<void>('local_terminal_write', { id, data: Array.from(data) })
export const localTerminalResize = (id: number, cols: number, rows: number) =>
  invoke<void>('local_terminal_resize', { id, cols, rows })
export const localTerminalClose = (id: number) => invoke<void>('local_terminal_close', { id })

export const subscribeLocalTerminal = (id: number, onEvent: (event: LocalTerminalEvent) => void): (() => void) =>
  subscribeChannel('local_terminal_subscribe', { id }, onEvent)

export const openPane = (hostId: string, cols: number, rows: number) =>
  invoke<[number, number]>('open_pane', { hostId, cols, rows })
export const closePane = (hostId: string, paneId: number) =>
  invoke<void>('close_pane', { hostId, paneId })
export const sendInput = (hostId: string, paneId: number, data: Uint8Array) =>
  invoke<void>('send_input', { hostId, paneId, data: Array.from(data) })
export const resizePty = (hostId: string, paneId: number, cols: number, rows: number) =>
  invoke<void>('resize_pty', { hostId, paneId, cols, rows })

export const subscribeSession = (hostId: string, channelFilter: number | null, onEvent: (event: SessionEvent) => void): (() => void) =>
  subscribeChannel('session_subscribe', { hostId, channel: channelFilter }, onEvent)
