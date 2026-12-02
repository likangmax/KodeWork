import { afterEach, describe, expect, it, vi } from 'vitest'

const mock = vi.hoisted(() => ({
  invoke: vi.fn(),
  channels: [] as { onmessage: (event: unknown) => void; cleanupCallback: ReturnType<typeof vi.fn> }[],
}))

vi.mock('@tauri-apps/api/core', () => ({
  Channel: class {
    onmessage: (event: unknown) => void = () => {}
    cleanupCallback = vi.fn()
    constructor() { mock.channels.push(this) }
  },
  invoke: mock.invoke,
}))

import { subscribeChannel } from './channel'

afterEach(() => {
  vi.unstubAllGlobals()
  mock.invoke.mockReset()
  mock.channels.length = 0
})

describe('native stream ownership', () => {
  it('does not register a channel in browser preview', () => {
    vi.stubGlobal('window', {})
    subscribeChannel('session_subscribe', {}, vi.fn())()
    expect(mock.invoke).not.toHaveBeenCalled()
    expect(mock.channels).toHaveLength(0)
  })

  it('disposes once and ignores callbacks after disposal', () => {
    vi.stubGlobal('window', { __TAURI_INTERNALS__: {} })
    mock.invoke.mockResolvedValue(undefined)
    const listener = vi.fn()
    const dispose = subscribeChannel('session_subscribe', { hostId: 'a' }, listener)
    const channel = mock.channels[0]
    expect(mock.invoke).toHaveBeenCalledWith('session_subscribe', { hostId: 'a', onEvent: channel })
    channel.onmessage('before')
    dispose()
    dispose()
    channel.onmessage('after')
    expect(listener.mock.calls).toEqual([['before']])
    expect(channel.cleanupCallback).toHaveBeenCalledTimes(1)
  })

  it('releases callbacks when the native registration rejects', async () => {
    vi.stubGlobal('window', { __TAURI_INTERNALS__: {} })
    mock.invoke.mockRejectedValue(new Error('registration failed'))
    const listener = vi.fn()
    const dispose = subscribeChannel('sftp_subscribe', { hostId: 'a' }, listener)
    const channel = mock.channels[0]
    await Promise.resolve()
    channel.onmessage('late')
    dispose()
    expect(channel.cleanupCallback).toHaveBeenCalledTimes(1)
    expect(listener).not.toHaveBeenCalled()
  })
})
