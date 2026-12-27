import { afterEach, expect, it, vi } from 'vitest'
import { newId } from '../new-id'

afterEach(() => vi.unstubAllGlobals())

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/

it('makes an id also where the page came over plain http', () => {
  expect(newId()).toMatch(UUID)
  const { crypto } = globalThis
  vi.stubGlobal('crypto', { getRandomValues: crypto.getRandomValues.bind(crypto) })
  const ids = Array.from({ length: 50 }, newId)
  for (const id of ids) expect(id).toMatch(UUID)
  expect(new Set(ids).size).toBe(50)
})
