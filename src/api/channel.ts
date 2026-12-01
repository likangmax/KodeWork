import { Channel, invoke } from '@tauri-apps/api/core'

export const isDesktop = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

/** Owns the callback lifecycle for every native event stream. */
export function subscribeChannel<T>(
  command: string,
  args: Record<string, unknown>,
  onEvent: (event: T) => void,
): () => void {
  if (!isDesktop()) return () => {}
  const channel = new Channel<T>()
  let active = true
  channel.onmessage = (event) => { if (active) onEvent(event) }
  const dispose = () => {
    if (!active) return
    active = false
    // Tauri currently has no public Channel.close. Keep the compatibility
    // workaround in one place, not in each feature's IPC adapter.
    const raw = channel as unknown as { cleanupCallback?: () => void }
    raw.cleanupCallback?.()
  }
  // A failed native registration cannot leave a callback hanging around.
  void invoke<void>(command, { ...args, onEvent: channel }).catch(dispose)
  return dispose
}
