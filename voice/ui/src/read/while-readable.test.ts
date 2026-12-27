import type { Host } from '@iii-dev/console-ui'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { doctor } from '../lib/client'
import type { DoctorResponse } from '../lib/types'
import { canRead, whileReadable } from './while-readable'

vi.mock('../lib/client', () => ({ doctor: vi.fn(), speak: vi.fn() }))

const report = (tts: Partial<DoctorResponse['tts']> = {}, chat_controls: boolean | undefined = true) =>
  ({ tts: { backend: 'piper', available: true, playing: 0, ...tts }, chat_controls }) as DoctorResponse
const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve() }

beforeEach(() => { vi.stubGlobal('window', new EventTarget()) })
afterEach(() => vi.unstubAllGlobals())

function rig() {
  let changed!: () => void
  const removed = vi.fn()
  const register = vi.fn(() => removed)
  const off = vi.fn()
  const host = {
    iii: { browserId: 'b', on: (_: string, f: () => void) => { changed = f; return off }, observe: () => off } } as unknown as Host
  return { host, register, removed, off, changed: () => changed() }
}

describe('what can be pressed to have something read', () => {
  it('is possible with a voice, where reading in the chat is switched on', () => {
    expect(canRead(report())).toBe(true)
    // A worker from before the switch always read.
    expect(canRead(report({}, undefined))).toBe(true)
    expect(canRead(report({}, false))).toBe(false)
    expect(canRead(report({ available: false }))).toBe(false)
    expect(canRead(report({ backend: 'off' }))).toBe(false)
  })
  it('comes and goes with the voice', async () => {
    const r = rig()
    vi.mocked(doctor).mockResolvedValue(report({ backend: 'off' }))
    const end = whileReadable(r.host, [r.register])
    await settle()
    expect(r.register).not.toHaveBeenCalled()
    vi.mocked(doctor).mockResolvedValue(report())
    r.changed()
    await settle()
    window.dispatchEvent(new Event('focus'))
    await settle()
    expect(r.register).toHaveBeenCalledOnce()
    // A worker that starts again takes nothing away.
    vi.mocked(doctor).mockRejectedValueOnce(new Error('gone'))
    r.changed()
    await settle()
    expect(r.removed).not.toHaveBeenCalled()
    end()
    expect(r.removed).toHaveBeenCalledOnce()
  })
  it('tells that somebody else may read now', async () => {
    const r = rig()
    vi.mocked(doctor).mockResolvedValue(report())
    const changed = vi.fn()
    whileReadable(r.host, [], changed)
    r.changed()
    expect(changed).toHaveBeenCalledOnce()
  })
})
