import type { ExtensionIii } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { DeviceApi } from '../lib/api'
import type { Bytes } from '../remote/api'
import { play } from '../remote/video'
import { canPlay, screenInput, startVideo } from './stageScreen'

describe('the live tab', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    vi.stubGlobal('document', Object.assign(new EventTarget(), { hidden: false }))
  })
  afterEach(() => {
    vi.unstubAllGlobals()
    vi.useRealTimers()
  })

  it('keeps pictures on iOS and on Android without a decoder', () => {
    vi.stubGlobal('VideoDecoder', undefined)
    expect(canPlay('android')).toBe(false)
    vi.stubGlobal('VideoDecoder', class {})
    expect(canPlay('ios-simulator')).toBe(false)
    expect(canPlay('android')).toBe(true)
  })

  it('passes picture touches through unchanged, including fractions', () => {
    const input = { run: vi.fn(), touch: vi.fn() }
    expect(screenInput(input)).toBe(input)
    screenInput(input)?.touch({ phase: 'down', x: 12.25, y: 32 })
    expect(input.touch).toHaveBeenCalledWith({ phase: 'down', x: 12.25, y: 32 })
  })

  it('sends both fingers in video pixels and lifts within the canvas after a turn', () => {
    const touch = vi.fn()
    const canvas = { current: { width: 720, height: 1600 } as HTMLCanvasElement }
    const input = screenInput({ touch, run: vi.fn() }, canvas)
    const fingers = { x: 110.7, y: 820, x2: 720, y2: -14 }
    input?.touch({ phase: 'down', ...fingers })
    Object.assign(canvas.current, { width: 1600, height: 720 })
    input?.touch({ phase: 'up', ...fingers })
    expect(touch.mock.calls.map(([point]) => point)).toEqual([
      { phase: 'down', x: 111, y: 820, x2: 719, y2: 0, picture: { width: 720, height: 1600 } },
      { phase: 'up', x: 111, y: 719, x2: 720, y2: 0, picture: { width: 1600, height: 720 } },
    ])
  })

  it('asks for video and rotation with the same device and holder as a touch', async () => {
    const call = vi.fn().mockResolvedValue({ ok: true })
    const api = new DeviceApi({ call } as unknown as ExtensionIii, 'android', 'default')
    await api.video('A')
    await api.rotate('A')
    await api.touch('A', { phase: 'down', x: 120, y: 320 })
    const device = { udid: 'A', tenant: 'default', holder: call.mock.calls[2][1].holder }
    expect(device.holder).toEqual(expect.any(String))
    expect(call.mock.calls.map(([id, args]) => [id, args])).toEqual([
      ['android::video', device],
      ['android::rotate', device],
      ['android::touch', { ...device, phase: 'down', x: 120, y: 320 }],
    ])
  })

  it.each(['function_not_found', 'refused'])('uses pictures straight away for %s', async (reason) => {
    const video = vi.fn().mockRejectedValue(new Error(reason))
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(3000)
    expect(video).toHaveBeenCalledOnce()
    expect(pictures).toHaveBeenCalledOnce()
    stop()
  })

  it.each(['refusal', 'end'])('shows pictures during a lock (%s) and asks every three seconds', async (kind) => {
    const locked = 'locked: Unlock the device.'
    const video = vi.fn().mockRejectedValue(new Error(locked))
    if (kind === 'end') video.mockResolvedValueOnce({ picture: ended(locked) })
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(2999)
    expect(pictures).toHaveBeenCalledWith('Unlock the device.')
    expect(video).toHaveBeenCalledOnce()
    await vi.advanceTimersByTimeAsync(3001)
    expect(video).toHaveBeenCalledTimes(3)
    visible(false)
    await vi.advanceTimersByTimeAsync(3000)
    expect(video).toHaveBeenCalledTimes(3)
    stop()
  })

  it.each(['configure', 'error'])('uses pictures on decoder %s failure without another packet', async (failure) => {
    const cancel = vi.fn()
    const picture: Bytes = {
      cancel,
      async *[Symbol.asyncIterator]() {
        yield new Uint8Array([0, 0, 0, 5, 1, 1, 66, 0, 32])
        await new Promise(() => {})
      },
    }
    class Decoder {
      static async isConfigSupported() {
        return { supported: true }
      }
      constructor(private options: VideoDecoderInit) {}
      configure() {
        if (failure === 'configure') throw new Error('bad description')
        setTimeout(() => this.options.error(new DOMException('decode failed')), 1)
      }
      close() {}
    }
    vi.stubGlobal('VideoDecoder', Decoder)
    const video = vi.fn().mockResolvedValue({ picture })
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(3000)
    expect(pictures).toHaveBeenCalledExactlyOnceWith()
    expect(cancel).toHaveBeenCalledOnce()
    expect(video).toHaveBeenCalledOnce()
    stop()
  })

  it('still treats an end frame as lease completion for devices and rejects a break', async () => {
    const paint = vi.fn()
    const { signal } = new AbortController()
    await expect(play(ended('locked: Unlock the device.'), paint, signal)).resolves.toBeUndefined()
    await expect(play(emptyStream(), paint, signal)).rejects.toThrow('the picture broke off')
    expect(paint).not.toHaveBeenCalled()
  })

  it('reconnects once when the stream breaks, then uses pictures', async () => {
    const video = vi.fn().mockImplementation(async () => ({ picture: emptyStream() }))
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(999)
    expect(video).toHaveBeenCalledOnce()
    expect(pictures).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(3000)
    expect(video).toHaveBeenCalledTimes(2)
    expect(pictures).toHaveBeenCalledOnce()
    stop()
  })

  it('stays on video when control is taken and given back within seconds', async () => {
    const changed = 'again: control changed'
    const video = vi
      .fn()
      .mockImplementation(async () => ({ picture: playing() }))
      .mockResolvedValueOnce({ picture: ended(changed) })
      .mockResolvedValueOnce({ picture: ended(changed) })
      // The worker may still be putting the old one away.
      .mockRejectedValueOnce(new Error(`handler error: ${changed}`))
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(video).toHaveBeenCalledTimes(4)
    await vi.advanceTimersByTimeAsync(15_000)
    expect(video).toHaveBeenCalledTimes(4)
    expect(pictures).not.toHaveBeenCalled()
    stop()
  })

  it('still counts a real break after a change of control', async () => {
    const video = vi
      .fn()
      .mockImplementation(async () => ({ picture: emptyStream() }))
      .mockResolvedValueOnce({ picture: ended('again: control changed') })
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(video).toHaveBeenCalledTimes(3)
    expect(pictures).toHaveBeenCalledOnce()
    stop()
  })

  it('cancels a retry while hidden and a stream that arrives after leaving', async () => {
    const cancel = vi.fn()
    const video = vi.fn().mockResolvedValueOnce({ picture: emptyStream() }).mockResolvedValue({ picture: { cancel } })
    const pictures = vi.fn()
    const stop = startVideo({ video }, 'A', vi.fn(), pictures)
    await vi.advanceTimersByTimeAsync(10)
    visible(false)
    await vi.advanceTimersByTimeAsync(3000)
    expect(video).toHaveBeenCalledOnce()
    visible(true)
    stop()
    await vi.advanceTimersByTimeAsync(0)
    expect(video).toHaveBeenCalledTimes(2)
    expect(cancel).toHaveBeenCalledOnce()
    expect(pictures).not.toHaveBeenCalled()
  })

  it('starts only when visible and cancels playback on hiding', async () => {
    visible(false)
    const cancel = vi.fn()
    const picture: Bytes = {
      cancel,
      async *[Symbol.asyncIterator]() {
        yield new Uint8Array()
        await new Promise(() => {})
      },
    }
    const video = vi.fn().mockResolvedValue({ picture })
    const stop = startVideo({ video }, 'A', vi.fn(), vi.fn())
    expect(video).not.toHaveBeenCalled()
    visible(true)
    await vi.advanceTimersByTimeAsync(0)
    visible(false)
    expect(cancel).toHaveBeenCalledOnce()
    stop()
  })
})

async function* ended(message: string) {
  const payload = new TextEncoder().encode(message)
  yield new Uint8Array([0, 0, 0, 1 + payload.length, 7, ...payload])
}

async function* playing() {
  yield new Uint8Array()
  await new Promise(() => {})
}

async function* emptyStream() {
  yield new Uint8Array()
}

function visible(show: boolean) {
  Object.assign(document, { hidden: !show })
  document.dispatchEvent(new Event('visibilitychange'))
}
