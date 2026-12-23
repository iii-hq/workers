const RELOADED_AT_KEY = 'iii-ade:stale-chunk-reload-at'
const RELOAD_GUARD_MS = 10_000

/**
 * A tab left open across an ADE upgrade still runs the old build, whose lazy
 * chunks are gone from the new server: Vite reports each failed import as
 * `vite:preloadError`. Reload only when the server's shell no longer names this
 * tab's entry script; a transient failure or a server that is down keeps the
 * tab (and its unsaved state) and lets the error surface.
 */
export function reloadOnStaleChunk(): void {
  window.addEventListener('vite:preloadError', async () => {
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
  })
}
