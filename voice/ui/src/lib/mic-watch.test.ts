import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { SILENCE_GRACE_MS, watchMicrophone } from './mic-watch'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

function rig(sound = false) {
  const heard = { sound }
  const track = Object.assign(new EventTarget(), { muted: false, readyState: 'live' as MediaStreamTrackState })
  const context = Object.assign(new EventTarget(), { state: 'running' as AudioContextState, resume: vi.fn(async () => {}) })
  const onChange = vi.fn()
  const end = watchMicrophone(track, context, () => heard.sound, onChange)
  const muted = (on: boolean) => { track.muted = on; track.dispatchEvent(new Event(on ? 'mute' : 'unmute')) }
  const state = (next: AudioContextState) => { context.state = next; context.dispatchEvent(new Event('statechange')) }
  return { track, context, onChange, end, muted, state, heard }
}

describe('a microphone that hears nothing any more', () => {
  it('says at once that it is unplugged', () => {
    const { track, onChange } = rig()
    track.readyState = 'ended'
    track.dispatchEvent(new Event('ended'))
    expect(onChange.mock.calls).toEqual([['gone']])
  })
  it('says after a moment that it is muted, and when it is heard again', () => {
    const { onChange, muted } = rig()
    muted(true)
    vi.advanceTimersByTime(SILENCE_GRACE_MS - 1)
    expect(onChange).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1)
    expect(onChange).toHaveBeenLastCalledWith('muted')
    muted(false)
    expect(onChange).toHaveBeenLastCalledWith(null)
  })
  it('says nothing of a mute that passes, nor of one while sound arrives', () => {
    const short = rig()
    short.muted(true)
    vi.advanceTimersByTime(200)
    short.muted(false)
    const wrong = rig(true)
    wrong.muted(true)
    vi.advanceTimersByTime(5 * SILENCE_GRACE_MS)
    expect(short.onChange).not.toHaveBeenCalled()
    expect(wrong.onChange).not.toHaveBeenCalled()
  })
  it('takes it back when one that calls itself muted is heard after all', () => {
    const { onChange, muted, heard } = rig()
    muted(true)
    vi.advanceTimersByTime(SILENCE_GRACE_MS)
    expect(onChange).toHaveBeenLastCalledWith('muted')
    heard.sound = true
    vi.advanceTimersByTime(SILENCE_GRACE_MS)
    expect(onChange).toHaveBeenLastCalledWith(null)
  })
  it('sees one that was muted from the start', () => {
    const track = Object.assign(new EventTarget(), { muted: true, readyState: 'live' as MediaStreamTrackState })
    const context = Object.assign(new EventTarget(), { state: 'running' as AudioContextState, resume: vi.fn(async () => {}) })
    const onChange = vi.fn()
    watchMicrophone(track, context, () => false, onChange)
    vi.advanceTimersByTime(SILENCE_GRACE_MS)
    expect(onChange).toHaveBeenCalledWith('muted')
  })
  it('wakes a stopped context, and says so when it stays', () => {
    const { context, onChange, state } = rig()
    state('suspended')
    expect(context.resume).toHaveBeenCalled()
    vi.advanceTimersByTime(SILENCE_GRACE_MS)
    expect(onChange).toHaveBeenLastCalledWith('stopped')
    state('running')
    expect(onChange).toHaveBeenLastCalledWith(null)
  })
  it('is quiet once the recording is over', () => {
    const { onChange, end, muted } = rig()
    muted(true)
    end()
    vi.advanceTimersByTime(5 * SILENCE_GRACE_MS)
    muted(false)
    expect(onChange).not.toHaveBeenCalled()
  })
})
