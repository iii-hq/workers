/**
 * Notices a socket that died without closing: the computer slept, the network
 * changed, a proxy forgot the connection. The browser still calls it open, so
 * the page would say it is live and wait for updates that never come.
 *
 * While the page is on screen and nothing was heard for `QUIET_MS`, one small
 * call asks the engine for a sign of life; nothing heard within `ANSWER_MS`
 * means the socket is dead, and `drop` closes it, so the SDK reconnects.
 * Coming back to the page, or online, asks at once.
 */
export const QUIET_MS = 20_000
export const ANSWER_MS = 15_000

export interface ConnectionWatchOptions {
  isConnected: () => boolean
  /** A small call that settles when the engine answers it, an error included. */
  ping: () => Promise<unknown>
  drop: () => void
}

export interface ConnectionWatch {
  /** Anything arrived from the engine. */
  heard: () => void
  stop: () => void
}

export function watchConnection({
  isConnected,
  ping,
  drop,
}: ConnectionWatchOptions): ConnectionWatch {
  let heardAt = Date.now()
  let asking = false

  const ask = async () => {
    if (asking || document.hidden || !isConnected()) return
    asking = true
    const askedAt = Date.now()
    let timer: ReturnType<typeof setTimeout> | undefined
    const answered = await Promise.race([
      ping().then(
        () => true,
        () => true,
      ),
      new Promise<false>((resolve) => {
        timer = setTimeout(() => resolve(false), ANSWER_MS)
      }),
    ])
    clearTimeout(timer)
    asking = false
    if (answered) heardAt = Date.now()
    // A slow link may hold the answer back while other messages arrive.
    if (heardAt > askedAt || answered || !isConnected()) return
    drop()
  }

  const timer = setInterval(() => {
    if (Date.now() - heardAt >= QUIET_MS) void ask()
  }, QUIET_MS / 4)
  const onReturn = () => void ask()
  window.addEventListener('focus', onReturn)
  window.addEventListener('online', onReturn)
  document.addEventListener('visibilitychange', onReturn)

  return {
    heard: () => {
      heardAt = Date.now()
    },
    stop: () => {
      clearInterval(timer)
      window.removeEventListener('focus', onReturn)
      window.removeEventListener('online', onReturn)
      document.removeEventListener('visibilitychange', onReturn)
    },
  }
}
