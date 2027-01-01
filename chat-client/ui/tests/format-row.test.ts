import { beforeEach, expect, it, vi } from 'vitest'

const kept = new Map<string, string>()
vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  useSyncExternalStore: (_: unknown, read: () => unknown) => read(),
}))
/** The page as it is after a reload, or a restart of the browser. */
const load = async () => {
  vi.resetModules()
  return (await import('../src/format-row')).useFormatting
}
beforeEach(() => {
  kept.clear()
  vi.stubGlobal('localStorage', {
    getItem: (key: string) => kept.get(key) ?? null,
    setItem: (key: string, value: string) => kept.set(key, value),
  })
})

it('the formatting row stays as it was left', async () => {
  const before = await load()
  expect(before()[0]).toBe(false)
  before()[1]()
  expect(before()[0]).toBe(true)
  const after = await load()
  expect(after()[0]).toBe(true)
  after()[1]()
  expect((await load())()[0]).toBe(false)
})

it('and opens where a browser keeps nothing', async () => {
  const no = () => {
    throw new Error('denied')
  }
  vi.stubGlobal('localStorage', { getItem: no, setItem: no })
  const use = await load()
  expect(use()[0]).toBe(false)
  use()[1]()
  expect(use()[0]).toBe(true)
})
