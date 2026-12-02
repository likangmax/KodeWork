import { invoke } from '@tauri-apps/api/core'
import { isDesktop } from './channel'

export const setAutostart = (enabled: boolean) => invoke<boolean>('set_autostart', { enabled })
export const autostartStatus = () => invoke<boolean>('autostart_status')

// --- Updater (tauri-plugin-updater) ---
export type UpdateCheck =
  | { status: 'unsupported' }
  | { status: 'up-to-date' }
  | { status: 'available'; version: string }
  | { status: 'error'; error: string }

export const checkForUpdates = async (): Promise<UpdateCheck> => {
  if (!isDesktop()) return { status: 'unsupported' }
  try {
    const { check } = await import('@tauri-apps/plugin-updater')
    const update = await check()
    if (!update) return { status: 'up-to-date' }
    return { status: 'available', version: update.version }
  } catch (error) {
    return { status: 'error', error: String(error) }
  }
}

export const installUpdate = async (): Promise<{ ok: boolean; error?: string }> => {
  // Stable machine code, not prose: the renderer localizes it so the message
  // follows the interface language instead of always being Chinese.
  if (!isDesktop()) return { ok: false, error: 'desktop-only' }
  try {
    const { check } = await import('@tauri-apps/plugin-updater')
    const update = await check()
    if (!update) return { ok: true }
    await update.downloadAndInstall()
    return { ok: true }
  } catch (error) {
    return { ok: false, error: String(error) }
  }
}
