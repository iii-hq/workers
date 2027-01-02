import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { fetchRuntime } from './runtime-info'

const fetch = vi.fn<(url: URL) => Promise<Response>>()
beforeEach(() => {
  fetch.mockReset()
  vi.stubGlobal('fetch', fetch)
  vi.stubGlobal('window', { location: { href: 'http://ade.test/#/chat' } })
})
afterEach(() => vi.unstubAllGlobals())

it('asks once for everybody who wants it at the same time', async () => {
  fetch.mockImplementation(async () => Response.json({ namespace: 'a' }))
  const answers = await Promise.all([fetchRuntime(), fetchRuntime()])
  expect(answers.map(({ value }) => value.namespace)).toEqual(['a', 'a'])
  expect(fetch).toHaveBeenCalledOnce()
  expect(String(fetch.mock.calls[0][0])).toBe('http://ade.test/runtime')
})

it('asks anew once the answer is there, and after a failure', async () => {
  fetch.mockRejectedValueOnce(new Error('offline'))
  await expect(fetchRuntime()).rejects.toThrow('offline')
  fetch.mockImplementation(async () => Response.json({ namespace: 'b' }))
  expect((await fetchRuntime()).value.namespace).toBe('b')
  fetch.mockImplementation(async () => new Response('', { status: 502 }))
  expect(await fetchRuntime()).toEqual({ ok: false, status: 502, value: {} })
})
