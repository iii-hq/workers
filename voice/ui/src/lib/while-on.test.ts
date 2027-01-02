import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { doctor } from './client'
import type { DoctorResponse } from './types'
import { canDictate, canRead, dictationWasOff, maySpeak, type Offer, rememberDictation, whileOn } from './while-on'

vi.mock('./client', () => ({ doctor: vi.fn(), speak: vi.fn() }))

type Parts = NonNullable<DoctorResponse['parts']>
const report = ({ tts = {}, stt = 'local', parts }: { tts?: Partial<DoctorResponse['tts']>; stt?: string; parts?: Partial<Parts> } = {}) => ({
  stt: { backend: stt },
  tts: { backend: 'piper', available: true, playing: 0, ...tts },
  ...(parts ? { parts: { dictation: true, read_aloud: true, voice_chat: true, ...parts } } : {}),
}) as DoctorResponse
const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve() }

beforeEach(() => { vi.stubGlobal('window', new EventTarget()) })
afterEach(() => vi.unstubAllGlobals())

function rig(when: Offer['when'] = canRead) {
  let changed!: () => void
  const removed = vi.fn()
  const put = vi.fn(() => removed)
  const off = vi.fn()
  const host = {
    iii: { browserId: 'b', on: (_: string, f: () => void) => { changed = f; return off }, observe: () => off } } as unknown as Host
  return { host, offer: { when, put }, put, removed, off, changed: () => changed() }
}

describe('what Voice puts on the screens', () => {
  it('follows the switches, and who listens and reads', () => {
    // A worker from before the switches does everything.
    expect([canDictate(report()), maySpeak(report()), canRead(report())]).toEqual([true, true, true])
    const off = report({ parts: { dictation: false } })
    expect([canDictate(off), canRead(off)]).toEqual([false, true])
    const silent = report({ parts: { read_aloud: false } })
    expect([canDictate(silent), maySpeak(silent), canRead(silent)]).toEqual([true, true, false])
    expect(maySpeak(report({ parts: { read_aloud: false, voice_chat: false } }))).toBe(false)
    expect(canDictate(report({ stt: 'off' }))).toBe(false)
    expect(maySpeak(report({ tts: { backend: 'off' } }))).toBe(false)
    const lacking = report({ tts: { available: false } })
    expect([maySpeak(lacking), canRead(lacking)]).toEqual([true, false])
  })
  it('comes and goes with its part, and nothing else does', async () => {
    const r = rig()
    const mic = rig(canDictate)
    vi.mocked(doctor).mockResolvedValue(report({ parts: { read_aloud: false } }))
    const end = whileOn(r.host, [r.offer, mic.offer])
    await settle()
    expect(r.put).not.toHaveBeenCalled()
    expect(mic.put).toHaveBeenCalledOnce()
    vi.mocked(doctor).mockResolvedValue(report())
    r.changed()
    await settle()
    window.dispatchEvent(new Event('focus'))
    await settle()
    expect(r.put).toHaveBeenCalledOnce()
    // A worker that starts again takes nothing away.
    vi.mocked(doctor).mockRejectedValueOnce(new Error('gone'))
    r.changed()
    await settle()
    expect(r.removed).not.toHaveBeenCalled()
    vi.mocked(doctor).mockResolvedValue(report({ parts: { dictation: false } }))
    r.changed()
    await settle()
    expect(mic.removed).toHaveBeenCalledOnce()
    end()
    expect(r.removed).toHaveBeenCalledOnce()
    expect(mic.removed).toHaveBeenCalledOnce()
  })
  it('says whether its part is off or the page goes, and goes before what takes its place', async () => {
    const order: string[] = []
    const one = (name: string, when: Offer['when']): Offer => ({ when, put: () => {
      order.push(`+${name}`)
      return (leaving) => { order.push(`-${name}${leaving ? ' for good' : ''}`) }
    } })
    const r = rig()
    vi.mocked(doctor).mockResolvedValue(report({ parts: { dictation: false } }))
    const end = whileOn(r.host, [one('mic', canDictate), { ...one('none', (now) => !canDictate(now)), meanwhile: true }])
    // Nobody knows yet: the console's own offer to install Voice stays away.
    expect(order).toEqual(['+none'])
    await settle()
    expect(order).toEqual(['+none'])
    vi.mocked(doctor).mockResolvedValue(report())
    r.changed()
    await settle()
    vi.mocked(doctor).mockResolvedValue(report({ parts: { dictation: false } }))
    r.changed()
    await settle()
    end()
    expect(order).toEqual(['+none', '-none', '+mic', '-mic', '+none', '-none for good'])
  })
  it('says what the worker answers, before anything is put on the screens by it', async () => {
    const r = rig()
    const order: string[] = []
    r.put.mockImplementation(() => { order.push('put'); return r.removed })
    vi.mocked(doctor).mockResolvedValue(report())
    whileOn(r.host, [r.offer], undefined, (now) => order.push(now.tts.backend))
    await settle()
    expect(order).toEqual(['piper', 'put'])
  })
  it('remembers in this browser that dictation is off, and is not hurt without a memory', () => {
    const kept = new Map<string, string>()
    vi.stubGlobal('localStorage', { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => kept.set(key, value), removeItem: (key: string) => kept.delete(key) })
    expect(dictationWasOff()).toBe(false)
    rememberDictation(false)
    expect(dictationWasOff()).toBe(true)
    rememberDictation(true)
    expect(dictationWasOff()).toBe(false)
    vi.stubGlobal('localStorage', undefined)
    rememberDictation(false)
    expect(dictationWasOff()).toBe(false)
  })
  it('asks again until the worker answered once', async () => {
    vi.useFakeTimers()
    const r = rig()
    vi.mocked(doctor).mockReset().mockRejectedValueOnce(new Error('starting')).mockResolvedValue(report())
    const end = whileOn(r.host, [r.offer])
    await vi.advanceTimersByTimeAsync(1_000)
    expect(r.put).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(1_500)
    expect(r.put).toHaveBeenCalledOnce()
    vi.mocked(doctor).mockRejectedValue(new Error('gone'))
    r.changed()
    await vi.advanceTimersByTimeAsync(10_000)
    expect(doctor).toHaveBeenCalledTimes(3)
    end()
    vi.useRealTimers()
  })
  it('is put anew when something else of it is on', async () => {
    const r = rig((now) => String(now.parts?.voice_chat))
    vi.mocked(doctor).mockResolvedValue(report({ parts: {} }))
    whileOn(r.host, [r.offer])
    await settle()
    vi.mocked(doctor).mockResolvedValue(report({ parts: { voice_chat: false } }))
    r.changed()
    await settle()
    expect(r.removed).toHaveBeenCalledOnce()
    expect(r.put).toHaveBeenCalledTimes(2)
  })
  it('tells that somebody else may read now', async () => {
    const r = rig()
    vi.mocked(doctor).mockResolvedValue(report())
    const changed = vi.fn()
    whileOn(r.host, [], changed)
    r.changed()
    expect(changed).toHaveBeenCalledOnce()
  })
})
