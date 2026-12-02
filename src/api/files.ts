import { invoke } from '@tauri-apps/api/core'
import { subscribeChannel } from './channel'

export type RemoteFileMeta = {
  name: string
  size: number
  is_dir: boolean
  modified_ms: number | null
}

export type TransferEvent =
  | { Progress: { id: string; progress: { transferred: number; total: number | null; speed_bps: number } } }
  | { State: { id: string; status: string } }
  | { Failed: { id: string; message: string } }

export const sftpList = (hostId: string, path: string) =>
  invoke<RemoteFileMeta[]>('sftp_list', { hostId, path })
export const sftpUpload = (hostId: string, localPath: string, remotePath: string) =>
  invoke<string>('sftp_upload', { hostId, localPath, remotePath, resume: true })
export type ClipboardPasteResult =
  | { kind: 'text'; text: string }
  | { kind: 'assets'; remote_paths: string[] }
  | { kind: 'empty' }
export const clipboardPaste = (hostId: string) =>
  invoke<ClipboardPasteResult>('clipboard_paste', { hostId })
export const clipboardCopyText = (text: string) =>
  invoke<void>('clipboard_copy_text', { text })
export const sftpDownload = (hostId: string, remotePath: string, localPath: string) =>
  invoke<string>('sftp_download', { hostId, remotePath, localPath, resume: true })
export const sftpPause = (hostId: string, transferId: string) =>
  invoke<void>('sftp_pause', { hostId, transferId })
export const sftpResume = (hostId: string, transferId: string) =>
  invoke<void>('sftp_resume', { hostId, transferId })
export const sftpCancel = (hostId: string, transferId: string) =>
  invoke<void>('sftp_cancel', { hostId, transferId })

export const subscribeSftp = (hostId: string, onEvent: (event: TransferEvent) => void): (() => void) =>
  subscribeChannel('sftp_subscribe', { hostId }, onEvent)
