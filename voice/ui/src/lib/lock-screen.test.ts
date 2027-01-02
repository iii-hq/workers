import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { showOnLockScreen } from './lock-screen'
import type { PlaybackState } from './playback'

class FakeMetadata {
  constructor(readonly init: MediaMetadataInit) {}
}
const session = {
  metadata: null as FakeMetadata | null,
  playbackState: 'none',
  handlers: new Map<string, (() => void) | null>(),
  setActionHandler(action: string, handler: (() => void) | null) {
    this.handlers.set(action, handler)
  },
}
let state: PlaybackState
let tell: () => void
const playback = {
  getState: () => state,
  subscribe: (listener: () => void) => { tell = listener; return () => { tell = () => {} } },
  pause: vi.fn(),
  resume: vi.fn(),
}
const stop = vi.fn()
const go = (phase: 'idle' | 'loading' | 'speaking' | 'paused') => { state = { phase }; tell() }

beforeEach(() => {
  state = { phase: 'idle' }
  session.metadata = null
  session.playbackState = 'none'
  session.handlers.clear()
  vi.clearAllMocks()
  vi.stubGlobal('navigator', { mediaSession: session })
  vi.stubGlobal('document', { baseURI: 'https://ade.test/behind/' })
  vi.stubGlobal('MediaMetadata', FakeMetadata)
})
afterEach(() => vi.unstubAllGlobals())

describe('the controls on the lock screen', () => {
  it('are there while something is read, and do what the player does', () => {
    showOnLockScreen(playback, stop)
    expect(session.metadata).toBeNull()
    go('loading'); go('speaking')
    expect(session.playbackState).toBe('playing')
    session.handlers.get('pause')?.()
    expect(playback.pause).toHaveBeenCalledOnce()
    go('paused')
    expect(session.playbackState).toBe('paused')
    // The key is for other sound then.
    expect(session.handlers.get('pause')).toBeNull()
    session.handlers.get('play')?.()
    expect(playback.resume).toHaveBeenCalledOnce()
    session.handlers.get('stop')?.()
    expect(stop).toHaveBeenCalledOnce()
  })

  it('stay the same between two clips, and go at the end', () => {
    showOnLockScreen(playback, stop)
    go('speaking')
    const { metadata } = session
    go('loading')
    expect(session.metadata).toBe(metadata)
    expect(session.playbackState).toBe('playing')
    go('speaking'); go('idle')
    expect(session.metadata).toBeNull()
    expect(session.playbackState).toBe('none')
    expect([...session.handlers.values()]).toEqual([null, null, null])
  })

  it('never say what is read', () => {
    showOnLockScreen(playback, stop)
    go('speaking')
    expect(session.metadata?.init).toEqual({
      title: 'Reading aloud',
      artist: 'iii',
      artwork: [{ src: 'https://ade.test/behind/icons/iii-192.png', sizes: '192x192', type: 'image/png' }],
    })
  })

  it('go with the page that showed them', () => {
    const hide = showOnLockScreen(playback, stop)
    go('speaking')
    hide()
    expect(session.metadata).toBeNull()
    go('speaking')
    expect(session.metadata).toBeNull()
  })

  it('leave out what a browser does not know', () => {
    const set = vi.spyOn(session, 'setActionHandler').mockImplementation((action, handler) => {
      if (action === 'stop') throw new TypeError('not supported')
      session.handlers.set(action, handler)
    })
    showOnLockScreen(playback, stop)
    expect(() => go('speaking')).not.toThrow()
    expect(session.handlers.get('pause')).toBeTypeOf('function')
    set.mockRestore()
    vi.stubGlobal('navigator', {})
    expect(() => showOnLockScreen(playback, stop)()).not.toThrow()
  })
})
