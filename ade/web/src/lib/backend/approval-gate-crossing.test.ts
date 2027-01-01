import { expect, it, vi } from 'vitest'

/** One stored entry; every read and write waits for its turn. */
const engine = vi.hoisted(() => ({
  stored: {} as Record<string, string[]>,
  turns: [] as (() => void)[],
}))

const turn = () => new Promise<void>((resolve) => engine.turns.push(resolve))

async function call(id: string, payload: { value?: unknown }) {
  if (id === 'approval-gate::configuration-id') return { id: 'my-gate' }
  await turn()
  const old_value = structuredClone(engine.stored)
  if (id === 'configuration::set')
    engine.stored = structuredClone(payload.value) as typeof engine.stored
  await turn()
  return id === 'configuration::set' ? { old_value } : { value: old_value }
}

vi.mock('@/lib/iii-client', () => ({ getIiiClient: async () => ({ call }) }))

/** A page of its own: another tab shares nothing but the stored entry. */
async function openPage() {
  vi.resetModules()
  return import('./approval-gate-lists')
}

const DENY = '!mail::*'

it('never loses a change of another writer without a word', async () => {
  const pages = [await openPage(), await openPage()]
  let lost = 0
  for (let seed = 1; seed <= 1500; seed++) {
    let random = seed * 7919
    const next = (below: number) => {
      random = (random * 1103515245 + 12345) % 2147483648
      return Math.floor((random / 2147483648) * below)
    }
    engine.stored = { rules: ['!approval::*'] }
    const told: (string | null)[] = []
    const denies = seed % 2 === 0
    const saves = pages.map(async (page, tab) => {
      for (const entry of denies ? [`t${tab}`] : [`t${tab}::a`, `t${tab}::b`]) {
        const { notice, notSaved } = await page.saveGateListChanges([
          { list: 'always_ask', entry, listed: true },
        ])
        told.push(notice, notSaved)
      }
    })
    // Somebody puts a deny line in front, by a single call.
    if (denies) {
      saves.push(
        turn().then(() => {
          const rules = [DENY, ...engine.stored.rules]
          engine.stored = { ...engine.stored, rules }
        }),
      )
    }
    let running = true
    const all = Promise.all(saves).then(() => {
      running = false
    })
    while (running) {
      for (let settle = 0; settle < 12; settle++) await Promise.resolve()
      if (engine.turns.length > 0)
        engine.turns.splice(next(engine.turns.length), 1)[0]()
    }
    await all
    const has = [...engine.stored.rules, ...(engine.stored.always_ask ?? [])]
    const wanted = denies
      ? [DENY, 't0', 't1']
      : ['t0::a', 't0::b', 't1::a', 't1::b']
    if (wanted.every((entry) => has.includes(entry))) continue
    lost++
    expect(told.some(Boolean), `seed ${seed}: ${JSON.stringify(has)}`).toBe(
      true,
    )
  }
  // Otherwise nothing above was tried.
  expect(lost).toBeGreaterThan(0)
}, 30_000)
