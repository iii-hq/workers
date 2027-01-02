/**
 * The controls a phone shows on its lock screen, and a computer in its media
 * panel, while something is read aloud: pause, go on, stop. The browser decides
 * whether to show them: Chrome leaves out a sound of under about five seconds.
 */
import type { BrowserPlayback } from './playback'

type Controlled = Pick<BrowserPlayback, 'subscribe' | 'getState' | 'pause' | 'resume'>

/** Follow `playback`; the answer ends it. `stop` is the reading's own, which knows more than the speaker. */
export function showOnLockScreen(playback: Controlled, stop: () => void): () => void {
  const session = typeof navigator === 'undefined' ? undefined : navigator.mediaSession
  if (!session || typeof MediaMetadata !== 'function') return () => {}
  let shown = false

  const handle = (action: MediaSessionAction, handler: (() => void) | null) => {
    try {
      session.setActionHandler(action, handler)
    } catch {
      // A browser that doesn't know this one shows the others.
    }
  }
  const hide = () => {
    if (!shown) return
    shown = false
    handle('play', null)
    handle('pause', null)
    handle('stop', null)
    session.metadata = null
    session.playbackState = 'none'
  }
  const follow = () => {
    const { phase } = playback.getState()
    if (phase === 'idle' || phase === 'error') return hide()
    if (!shown) {
      shown = true
      // Never what is read, nor whose chat it is: anybody can see a locked screen.
      session.metadata = new MediaMetadata({
        title: 'Reading aloud',
        artist: 'iii',
        artwork: [{ src: new URL('./icons/iii-192.png', document.baseURI).href, sizes: '192x192', type: 'image/png' }],
      })
      handle('play', playback.resume)
      handle('stop', stop)
    }
    // Between two clips it still reads, or the controls would blink at each.
    session.playbackState = phase === 'paused' ? 'paused' : 'playing'
    // While it is paused the key is for whatever else sounds on the page.
    handle('pause', phase === 'paused' ? null : playback.pause)
  }

  follow()
  const unfollow = playback.subscribe(follow)
  return () => {
    unfollow()
    hide()
  }
}
