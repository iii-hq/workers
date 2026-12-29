import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const fetched = vi.fn()

beforeEach(() => {
  vi.resetModules()
  vi.stubGlobal('window', { location: { href: 'http://127.0.0.1:3113/' } })
  vi.stubGlobal('fetch', fetched)
})
afterEach(() => {
  fetched.mockReset()
  vi.unstubAllGlobals()
})

const load = async () => (await import('./home-runtime')).fetchHomeRuntime

it('reads once, and takes an older ADE that names no version', async () => {
  fetched.mockResolvedValue(Response.json({ engine_url: 'ws://127.0.0.1:1' }))
  const read = await load()
  expect(await read()).toEqual({ engineUrl: 'ws://127.0.0.1:1' })
  await read()
  expect(fetched).toHaveBeenCalledTimes(1)
})

it('reads again after an error answer and after no answer', async () => {
  fetched
    .mockResolvedValueOnce(new Response('', { status: 503 }))
    .mockRejectedValueOnce(new TypeError('failed to fetch'))
    .mockResolvedValueOnce(Response.json({ version: '1.18.4' }))
  const read = await load()
  expect(await read()).toEqual({})
  expect(await read()).toEqual({})
  expect((await read()).adeVersion).toBe('1.18.4')
})
