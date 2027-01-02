const RELOADED_AT_KEY = 'iii-ade:stale-chunk-reload-at'
const RELOAD_GUARD_MS = 10_000

/** How long a reload gets to replace the page before it counts as refused. */
export const RELOAD_WAIT_MS = 3_000

/** Failures whose caller deals with them itself. */
const handled = new WeakSet<object>()

/**
 * Run an import whose failure must not reload the page by itself: it may only
 * be a screen the pointer passed over, with unsaved work open beside it.
 */
export async function handlingFailure<T>(load: () => Promise<T>): Promise<T> {
  try {
    return await load()
  } catch (error) {
    if (error instanceof Object) handled.add(error)
    throw error
  }
}

/**
 * A tab left open across an ADE upgrade still runs the old build, whose lazy
 * chunks are gone from the new server: Vite reports each failed import as
 * `vite:preloadError`. Reload only when the server's shell no longer names this
 * tab's entry script; a transient failure or a server that is down keeps the
 * tab (and its unsaved state) and lets the error surface.
 */
export function reloadOnStaleChunk(): void {
  window.addEventListener('vite:preloadError', (event) => {
    // Vite reports the error first and throws it then: by the next task a
    // caller that handles it has said so.
    setTimeout(() => {
      if (!handled.has(event.payload)) void reloadIfStale()
    })
  })
}

let reloading: Promise<void> | undefined

/**
 * Reload onto a newer build, if there is one. Resolves when the page stays:
 * there is none, or the person chose to stay because of unsaved work. Several
 * screens may ask at once.
 */
export function reloadIfStale(): Promise<void> {
  reloading ??= reloadOnce().finally(() => {
    reloading = undefined
  })
  return reloading
}

async function reloadOnce(): Promise<void> {
  const entry = document
    .querySelector('script[type="module"][src]')
    ?.getAttribute('src')
  if (!entry) return
  try {
    const shell = await fetch(document.baseURI, { cache: 'no-store' })
    if (!shell.ok || (await shell.text()).includes(entry)) return
    const now = Date.now()
    const last = Number(sessionStorage.getItem(RELOADED_AT_KEY))
    if (now - last < RELOAD_GUARD_MS) return
    sessionStorage.setItem(RELOADED_AT_KEY, String(now))
  } catch {
    // Server unreachable, or no guard storage (a reload could loop).
    return
  }
  window.location.reload()
  await new Promise((resolve) => setTimeout(resolve, RELOAD_WAIT_MS))
}

/**
 * Try a failed chunk again: Chromium keeps answering its import with the same
 * failure until the page is loaded anew. A server that is still down keeps the
 * tab as it is.
 */
export async function reloadToRetry(): Promise<void> {
  const shell = await fetch(document.baseURI, { cache: 'no-store' }).catch(
    () => null,
  )
  if (shell?.ok) window.location.reload()
}
