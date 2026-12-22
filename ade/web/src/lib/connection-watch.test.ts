// @vitest-environment jsdom

import { registerWorker } from 'iii-browser-sdk'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  ANSWER_MS,
  type ConnectionWatch,
  QUIET_MS,
  watchConnection,
} from './connection-watch'
import { dropSocket } from './iii-client'

describe('watchConnection (A16)', () => {
  let watch: ConnectionWatch
  const drop = vi.fn()
  let ping = vi.fn<() => Promise<unknown>>()

  beforeEach(() => {
    vi.useFakeTimers()
    drop.mockReset()
    ping = vi.fn(() => new Promise(() => undefined))
    watch = watchConnection({ isConnected: () => true, ping, drop })
  })
  afterEach(() => {
    watch.stop()
    vi.useRealTimers()
  })

  it('drops a socket that says nothing, not even to a call', async () => {
    await vi.advanceTimersByTimeAsync(QUIET_MS)
    expect(ping).toHaveBeenCalledTimes(1)
    expect(drop).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(ANSWER_MS)
    expect(drop).toHaveBeenCalledTimes(1)
  })

  it('asks at once when the person comes back to the page', async () => {
    window.dispatchEvent(new Event('focus'))
    await vi.advanceTimersByTimeAsync(ANSWER_MS)
    expect(drop).toHaveBeenCalledTimes(1)
  })

  it('keeps a socket that answers, even with an error', async () => {
    ping.mockRejectedValue(new Error('function_not_found'))
    await vi.advanceTimersByTimeAsync(QUIET_MS * 3)
    expect(ping.mock.calls.length).toBeGreaterThan(1)
    expect(drop).not.toHaveBeenCalled()
  })

  it('keeps a slow one that still delivers other messages', async () => {
    await vi.advanceTimersByTimeAsync(QUIET_MS)
    await vi.advanceTimersByTimeAsync(1)
    watch.heard()
    await vi.advanceTimersByTimeAsync(ANSWER_MS)
    expect(drop).not.toHaveBeenCalled()
  })

  it('asks nothing while messages arrive', async () => {
    for (let i = 0; i < 20; i++) {
      await vi.advanceTimersByTimeAsync(QUIET_MS / 4)
      watch.heard()
    }
    expect(ping).not.toHaveBeenCalled()
  })
})

describe('dropSocket', () => {
  it("closes the real SDK's socket, which then connects again", () => {
    vi.useFakeTimers()
    const sockets: { onclose?: () => void; close: () => void }[] = []
    class FakeSocket {
      static OPEN = 1
      readyState = 1
      onclose?: () => void
      close = vi.fn(() => this.onclose?.())
      send = vi.fn()
      constructor() {
        sockets.push(this)
      }
    }
    vi.stubGlobal('WebSocket', FakeSocket)
    vi.spyOn(console, 'debug').mockImplementation(() => undefined)
    const sdk = registerWorker('ws://engine.test')
    dropSocket(sdk)
    expect(sockets[0].close).toHaveBeenCalled()
    vi.advanceTimersByTime(5_000)
    expect(sockets).toHaveLength(2)
    void sdk.shutdown()
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })
})
