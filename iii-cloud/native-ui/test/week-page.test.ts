/** The week on its page while it is read: true from the first moment, and still once it stands. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, DESK, PHONE, read, tagged, type Worker, worker } from './fake'
import { giveInside, inside } from './inside'
import { deployment, type Json, MINUTE, NOW, type World, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const whole = (cloud: World = world()) => giveInside(worker(cloud), inside())
/** A worker that says what an environment sent up only when it is let. */
function slow(): { w: Worker; let: (which?: RegExp) => void } {
  const w = whole()
  const before = w.more['iii-cloud::api']
  let may = /^$/
  const waits: [string, () => void][] = []
  w.more['iii-cloud::api'] = async (p, h) => {
    const path = String(p.path)
    if ((p.query as Json)?.since && !may.test(path)) await new Promise<void>((go) => waits.push([path, go]))
    return before(p, h)
  }
  return {
    w,
    let: (which = /./) => {
      may = which
      for (const [path, go] of waits) if (which.test(path)) go()
    },
  }
}
interface Node {
  id: number
  type: string
  props: Json
  slots?: Record<string, Node[]>
}
const WIDE = PHONE.width - 32
/** The bars, by their node, each with how far it is from where the row begins, and how wide. */
function bars(): { id: number; x: number; wide: number }[] {
  const rows = host.findAll({ type: 'Row' } as never) as unknown as Node[]
  const row = rows.find((r) => r.props.a11yLabel === read(host, 'week-title')[0]) as Node
  let x = 0
  const all = Object.values(row.slots ?? {})
    .flat()
    .flatMap((c) => {
      const [from, wide] = [x, Number(c.props[c.type === 'Spacer' ? 'size' : 'width'] ?? 0)]
      x += wide
      return c.type === 'Spacer' ? [] : [{ id: c.id, x: from, wide }]
    })
  // The row is as wide as the week, however few stand there: from right to left it begins at the other side.
  expect(x).toBeCloseTo(WIDE, 3)
  return all
}

describe('the week, while it is read', () => {
  it('says what the projects tell of it already, and how many it still waits for', async () => {
    const { w, let: go } = slow()
    host = await app(w, { env: PHONE })
    await host.mount('week', {})
    await host.tick(2000)
    expect(host.findAll({ type: 'Spinner' } as never)).toHaveLength(0)
    expect(read(host, 'week-title')[0]).toMatch(/^At least \d+ went live$/)
    const rows = tagged(host, 'week:')
    expect(rows.length).toBeGreaterThan(4)
    expect(read(host, 'week-text')).toEqual([`Still reading ${rows.length} of ${rows.length}.`])
    for (const row of rows) expect([row, read(host, `week:${row}`)[1]]).toEqual([row, 'Reading…'])
    const first = bars().length
    expect(first).toBeGreaterThan(0)
    go(/cour-prod/)
    await host.tick(500)
    expect(read(host, 'week-text')).toEqual([`Still reading ${rows.length - 1} of ${rows.length}.`])
    go()
    await host.tick(500)
    expect(read(host, 'week-title')[0]).toMatch(/^\d+ went live$/)
    expect(read(host, 'week-text')[0]).not.toMatch(/reading/)
    for (const row of rows) expect(read(host, `week:${row}`)[1]).toMatch(/went live|failed|waits|on its way/)
    expect(bars().length).toBeGreaterThan(first)
  })

  it('writes what it keeps once, however many answered', async () => {
    const { w, let: go } = slow()
    host = await app(w, { env: DESK })
    await host.mount('week', {})
    await host.tick(2000)
    const { storage } = host
    let times = 0
    const set = storage.set.bind(storage)
    storage.set = (key: string, value: unknown) => {
      if (key === 'week') times++
      return set(key, value as never)
    }
    go()
    await host.tick(2000)
    expect(times).toBe(1)
    expect(Object.keys(storage.get('week') as object).length).toBeGreaterThan(3)
  })

  it('draws no bar again that stands where it stood', async () => {
    const w = whole()
    host = await app(w, { env: PHONE })
    await host.mount('week', {})
    await host.tick(2000)
    const before = bars()
    w.cloud.deployments['cour-prod'].unshift(
      deployment({ n: 90, env: 'cour-prod', asked: NOW, took: 60, by: 'Leo', sha: 'f00', message: 'Mend it' }),
    )
    await host.tick(16 * MINUTE)
    const after = bars()
    expect(after).toHaveLength(before.length + 1)
    expect(after.map((b) => b.id)).toEqual(expect.arrayContaining(before.map((b) => b.id)))
  })

  it('has the oldest at the left also where a row begins at the right', async () => {
    const at: number[][] = []
    for (const locale of ['en-US', 'ar-EG']) {
      if (at.length) host.dispose()
      host = await app(whole(), { env: { ...PHONE, platform: 'android', locale } })
      await host.mount('week', {})
      await host.tick(2000)
      at.push(bars().map((b) => Math.round(locale === 'en-US' ? b.x : WIDE - b.x - b.wide)))
    }
    expect(at[1].reverse()).toEqual(at[0])
    expect(at[0].length).toBeGreaterThan(4)
  })
})
