import { describe, expect, it } from 'vitest'
import { groupScopes } from '../src/families'

const of = (...names: string[]) => names.map((name) => ({ name, keys: 2 }))
/** `label ×members` for a family, the name for a scope alone. */
const grouped = (...names: string[]) => groupScopes(of(...names), async () => {})
const rows = async (...names: string[]) =>
  (await grouped(...names)).map((g) => (g.kind === 'family' ? `${g.label} ×${g.members.length}` : g.name))
const hash = (i: number) => `a${i}b3c4d5e6f7`.slice(0, 12)

describe('machine-made scopes', () => {
  it('are one row with a count, from three members up', async () => {
    const names = [0, 1, 2].map((i) => `console-${hash(i)}-batch`)
    expect(await rows('orders', ...names)).toEqual(['orders', 'console-…-batch ×3'])
    expect(await rows('orders', ...names.slice(0, 2))).toEqual(['orders', ...names.slice(0, 2)])
  })

  it('differ by a uuid, a hash, a number or a date', async () => {
    const uuid = (i: number) => `3f2b1c4d-5e6f-4a1b-8c2d-00000000000${i}`
    expect(await rows(...[1, 2, 3].map((i) => `session:${uuid(i)}`))).toEqual(['session:… ×3'])
    expect(await rows('run-104120', 'run-104130', 'run-109990')).toEqual(['run-… ×3'])
    expect(await rows('daily-2026-12-01', 'daily-2026-12-02', 'daily-2026-12-03')).toEqual(['daily-… ×3'])
    expect(await rows('log.2026-12-01T10:00:00Z', 'log.2026-12-01T11:00:00Z', 'log.2026-12-02T10:00:00Z')).toEqual([
      'log.… ×3',
    ])
  })

  it('may have more than one such part', async () => {
    expect(await rows('run-104120/step-501', 'run-104130/step-777', 'run-109990/step-502')).toEqual(['run-…/step-… ×3'])
    // What they have in common stays in the name.
    const steps = Array.from({ length: 10 }, (_, i) => `run-104120/step-${i + 1}`)
    expect(await rows(...steps)).toEqual(['run-104120/step-… ×10'])
  })

  it('keep the keys and members of the family, where its first member was', async () => {
    const groups = await grouped('a', 'run-104120', 'b', 'run-104130', 'run-109990')
    expect(groups.map((g) => g.kind)).toEqual(['scope', 'family', 'scope'])
    const family = groups[1]
    expect(family.kind === 'family' && family.members.map((m) => m.name)).toEqual([
      'run-104120',
      'run-104130',
      'run-109990',
    ])
    expect(family.keys).toBe(6)
  })
})

describe("a person's names stay on their own", () => {
  it.each([
    ['plain words', ['orders', 'orders-archive', 'orders-eu']],
    ['small numbers', ['board-1', 'board-2', 'board-3']],
    ['years', ['budget-2024', 'budget-2025', 'budget-2026']],
    ['rooms', ['room-101', 'room-102', 'room-203']],
    ['error codes', ['error-404', 'error-500', 'error-503']],
    ['standards', ['iso-9001', 'iso-27001', 'iso-14001']],
    ['two such numbers', ['room-101-floor-1', 'room-102-floor-1', 'room-203-floor-2']],
    ['versions', ['checkout-v1', 'checkout-v2', 'checkout-v3']],
    ['words that are hex', ['menu-defaced', 'menu-effaced', 'menu-acceded']],
    ['digits glued to a word', ['run1041', 'run1042', 'run1043']],
    ['nothing before the part', ['10412', '10413', '10999']],
    ['only a separator before it', ['-10412', '-10413', '-10999']],
    ['a short hex', ['x-a1b2', 'x-c3d4', 'x-e5f6']],
    ['different suffixes', ['run-10412-a', 'run-10413-b', 'run-10999-c']],
  ])('%s', async (_, names) => {
    expect(await rows(...names)).toEqual(names)
  })

  it('a number a person could type groups only when there are many', async () => {
    const ten = Array.from({ length: 10 }, (_, i) => `worker-${i + 1}`)
    expect(await rows(...ten)).toEqual(['worker-… ×10'])
    expect(await rows(...ten.slice(0, 9))).toEqual(ten.slice(0, 9))
  })

  it('no scope is lost or repeated, whatever the names', async () => {
    const names = ['run-10412-501', 'run-10412-502', 'run-10413-501', 'run-10999-501', 'a-501', '', '…', 'family x']
    const all = (await grouped(...names)).flatMap((g) => (g.kind === 'family' ? g.members.map((m) => m.name) : g.name))
    expect([...all].sort()).toEqual([...names].sort())
    const ids = (await grouped(...names)).map((g) => g.id)
    expect(new Set(ids).size).toBe(ids.length)
  })
})

it('goes over tens of thousands of names a few at a time', async () => {
  const names = Array.from({ length: 20_000 }, (_, i) => `tenant-${i}:run-${(i * 7919).toString(16)}-${i}:batch`)
  let steps = 1
  const groups = await groupScopes(of(...names), async () => {
    steps++
  })
  expect(groups[0]).toMatchObject({ kind: 'family', label: 'tenant-…:run-…-…:batch' })
  // Each of the three times it goes over them.
  expect(steps).toBeGreaterThanOrEqual(60)
})
