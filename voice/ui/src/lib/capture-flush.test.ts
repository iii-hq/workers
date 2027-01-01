import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { startCapture } from './capture'

/** The page's end of the line to the recorder. What the recorder sends waits until the test delivers it. */
const port = { onmessage: null as ((event: { data: unknown }) => void) | null, postMessage: vi.fn() }
const listens = { addEventListener: vi.fn(), removeEventListener: vi.fn() }
/** One that hears: nothing is said about it. */
const track = { stop: vi.fn(), muted: false, readyState: 'live', ...listens }
const node = () => ({ connect: vi.fn(), disconnect: vi.fn() })

beforeEach(() => {
  vi.useFakeTimers()
  port.onmessage = null
  port.postMessage.mockClear()
  track.stop.mockClear()
  class Context {
    state = 'running'
    sampleRate = 16_000
    audioWorklet = { addModule: async () => {} }
    createMediaStreamSource = node
    createAnalyser = node
    addEventListener = listens.addEventListener
    removeEventListener = listens.removeEventListener
    close = async () => {}
  }
  const worklet = class { port = port; disconnect = vi.fn() }
  vi.stubGlobal('window', { isSecureContext: true, AudioContext: Context, setTimeout, clearTimeout })
  vi.stubGlobal('navigator', { mediaDevices: { getUserMedia: async () => ({ getTracks: () => [track], getAudioTracks: () => [track] }) } })
  vi.stubGlobal('AudioWorkletNode', worklet)
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

const lastSound = () => {
  port.onmessage?.({ data: { pcm16: new Int16Array([1, 2]).buffer } })
  port.onmessage?.({ data: { flushed: true } })
}

it('keeps the last sound when the page is stuck as the recording stops', async () => {
  const onChunk = vi.fn()
  const capture = await startCapture({ onChunk })
  const stopped = capture.stop()
  expect(port.postMessage).toHaveBeenCalledExactlyOnceWith({ flush: true })
  // The timer that is due goes first, and what waited comes behind it.
  await vi.runOnlyPendingTimersAsync()
  lastSound()
  await stopped
  expect(onChunk).toHaveBeenCalledExactlyOnceWith({ pcm16: new Int16Array([1, 2]) })
  expect(track.stop).toHaveBeenCalledOnce()
})

it('does not wait for longer than 300 ms when nothing comes', async () => {
  const capture = await startCapture({ onChunk: vi.fn() })
  const stopped = capture.stop()
  await vi.advanceTimersByTimeAsync(299)
  expect(track.stop).not.toHaveBeenCalled()
  await vi.advanceTimersByTimeAsync(1)
  await stopped
  expect(track.stop).toHaveBeenCalledOnce()
  expect(port.onmessage).toBeNull()
})
