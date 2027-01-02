import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  handlingFailure,
  RELOAD_WAIT_MS,
  reloadIfStale,
  reloadOnStaleChunk,
  reloadToRetry,
} from './reload-on-stale-chunk'

describe('reloadOnStaleChunk', () => {
  const reload = vi.fn()
  const fetchShell = vi.fn()
  const oldEntry = './assets/index-old.js'
  const shellWith = (entry: string) =>
    new Response(`<script type="module" crossorigin src="${entry}"></script>`)

  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    const stored = new Map<string, string>()
    vi.stubGlobal(
      'window',
      Object.assign(new EventTarget(), { location: { reload } }),
    )
    vi.stubGlobal('document', {
      baseURI: 'http://ade.test/',
      querySelector: () => ({ getAttribute: () => oldEntry }),
    })
    vi.stubGlobal('fetch', fetchShell)
    vi.stubGlobal('sessionStorage', {
      getItem: (key: string) => stored.get(key) ?? null,
      setItem: (key: string, value: string) => stored.set(key, value),
    })
    reload.mockClear()
    fetchShell.mockReset()
    fetchShell.mockImplementation(async () =>
      shellWith('./assets/index-new.js'),
    )
  })

  afterEach(() => {
    vi.useRealTimers()
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  /** As Vite does it: the event names the error, then the import throws it. */
  const failedImport = async () => {
    const error = new TypeError('chunk is gone')
    window.dispatchEvent(
      Object.assign(new Event('vite:preloadError', { cancelable: true }), {
        payload: error,
      }),
    )
    throw error
  }
  const preloadError = async () => {
    await failedImport().catch(() => undefined)
    await vi.advanceTimersByTimeAsync(RELOAD_WAIT_MS)
  }

  it('reloads once when the server now serves a newer build', async () => {
    reloadOnStaleChunk()

    await preloadError()

    expect(fetchShell).toHaveBeenCalledWith('http://ade.test/', {
      cache: 'no-store',
    })
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('does not reload when the build is unchanged (a transient failure)', async () => {
    fetchShell.mockImplementation(async () => shellWith(oldEntry))
    reloadOnStaleChunk()

    await preloadError()

    expect(reload).not.toHaveBeenCalled()
  })

  it('does not reload while the server is unreachable', async () => {
    fetchShell.mockRejectedValue(new TypeError('connection refused'))
    reloadOnStaleChunk()

    await preloadError()

    expect(reload).not.toHaveBeenCalled()
  })

  it('lets the error surface when it already reloaded moments ago', async () => {
    const now = vi.spyOn(Date, 'now').mockReturnValue(100_000)
    reloadOnStaleChunk()
    await preloadError()

    now.mockReturnValue(105_000)
    await preloadError()

    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('reloads again once the guard window has passed', async () => {
    const now = vi.spyOn(Date, 'now').mockReturnValue(100_000)
    reloadOnStaleChunk()
    await preloadError()

    now.mockReturnValue(111_000)
    await preloadError()

    expect(reload).toHaveBeenCalledTimes(2)
  })

  it('leaves a chunk to the caller that handles its failure', async () => {
    reloadOnStaleChunk()

    await handlingFailure(failedImport).catch(() => undefined)
    await vi.advanceTimersByTimeAsync(RELOAD_WAIT_MS)
    expect(reload).not.toHaveBeenCalled()

    await preloadError()
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('still reloads for another chunk while a handled import is under way', async () => {
    reloadOnStaleChunk()
    void handlingFailure(() => new Promise(() => {}))

    await preloadError()

    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('says so when the page stays after all, once for everybody who asked', async () => {
    const stayed = vi.fn()
    void reloadIfStale().then(stayed)
    void reloadIfStale().then(stayed)
    await vi.advanceTimersByTimeAsync(RELOAD_WAIT_MS - 1)
    expect(reload).toHaveBeenCalledTimes(1)
    expect(stayed).not.toHaveBeenCalled()

    await vi.advanceTimersByTimeAsync(1)
    expect(stayed).toHaveBeenCalledTimes(2)
  })

  it('reloads to try again, but not while the server is unreachable', async () => {
    fetchShell.mockRejectedValueOnce(new TypeError('connection refused'))
    await reloadToRetry()
    expect(reload).not.toHaveBeenCalled()

    fetchShell.mockImplementation(async () => shellWith(oldEntry))
    await reloadToRetry()
    expect(reload).toHaveBeenCalledTimes(1)
  })
})
