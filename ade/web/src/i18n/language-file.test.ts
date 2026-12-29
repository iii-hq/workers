// @vitest-environment jsdom

import { beforeEach, expect, it, vi } from 'vitest'

beforeEach(() => {
  vi.resetModules()
  localStorage.clear()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
})

it.each<[string, (signal: AbortSignal) => Promise<Response>]>([
  ['is gone', async () => new Response('', { status: 404 })],
  // A server that answers an unknown address with the console's page.
  ['is a page', async () => new Response('<!doctype html>')],
  [
    'hangs',
    (signal) =>
      new Promise((_, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason))
      }),
  ],
])(
  'starts in English when the file %s',
  async (_, answer) => {
    const fetched = vi.fn((_url: string, init: RequestInit) =>
      answer(init.signal as AbortSignal),
    )
    vi.stubGlobal('fetch', fetched)
    const { MAX_WAIT_MS } = await import('./initialize')
    const { startLanguage } = await import('./language')
    const { getLocale } = await import('gt-react')
    localStorage.setItem('iii-language', 'de')
    const start = performance.now()
    await startLanguage()
    expect(performance.now() - start).toBeLessThan(MAX_WAIT_MS + 1500)
    expect(getLocale()).toBe('en')
    // Once: a file that isn't there isn't asked for again and again.
    expect(fetched).toHaveBeenCalledTimes(1)
  },
  10_000,
)
