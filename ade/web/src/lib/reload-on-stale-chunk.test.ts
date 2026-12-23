import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { reloadOnStaleChunk } from './reload-on-stale-chunk'

describe('reloadOnStaleChunk', () => {
  const reload = vi.fn()
  const fetchShell = vi.fn()
  const oldEntry = './assets/index-old.js'
  const shellWith = (entry: string) =>
    new Response(`<script type="module" crossorigin src="${entry}"></script>`)

  beforeEach(() => {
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
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  const preloadError = async () => {
    window.dispatchEvent(new Event('vite:preloadError', { cancelable: true }))
    await new Promise((resolve) => setTimeout(resolve, 0))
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
})
