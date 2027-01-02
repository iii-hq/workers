/**
 * A page is never wider than its screen. Apple's app says that it is as wide as what stands in it asks for, so what
 * asks for a part of that makes it wider once it was too wide, and for good: what fills a page has weights, and only
 * what scrolls has widths that follow it.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { farm, giveComputers } from './computers'
import { app, FOLD, type Worker, worker } from './fake'
import { asked, asking, feed, MEASURED, mended, watching, withHands } from './hands'
import { giveInside, inside } from './inside'
import { answerLog, answerSaid, LOGS, ORDER, show } from './logs'
import { giveUp, rising } from './up'
import { answer, at, type Json, world } from './world'

let host: TestHost
afterEach(() => host.dispose())

interface Drawn {
  type: string
  props?: Json
  slots?: Record<string, Drawn[]>
}
const SCROLLS = new Set(['Scroll', 'List', 'Grid', 'Sheet'])
/** How wide each thing is that asks for a width of its own, but for what scrolls. */
function widths(): string[] {
  const out: string[] = []
  const walk = (n: Drawn, at: string) => {
    const w = n.props?.width
    if (typeof w === 'number' && w > 0) out.push(`${at}${n.type} ${n.props?.testTag ?? ''} ${w}`)
    if (SCROLLS.has(n.type)) return
    for (const [slot, all] of Object.entries(n.slots ?? {}))
      for (const [i, c] of all.entries()) walk(c, `${at}${n.type}.${slot}${i} `)
  }
  for (const root of [host.tree()].flat() as unknown as Drawn[]) walk(root, '')
  return out
}
/** The shares that no app takes: over a million, or not more than none, it is as if there were none, and what has it isn't seen. */
function lost(): string[] {
  const out: string[] = []
  const walk = (n: Drawn) => {
    const w = n.props?.weight
    if (w !== undefined && w !== null && !(Number(w) > 0 && Number(w) <= 1e6))
      out.push(`${n.type} ${n.props?.testTag ?? ''} ${w}`)
    for (const all of Object.values(n.slots ?? {})) all.forEach(walk)
  }
  for (const root of [host.tree()].flat() as unknown as Drawn[]) walk(root)
  return out
}
const whole = () => {
  const w = giveComputers(giveInside(worker(world(), { without: new Set() }), inside()), farm())
  const other = w.more['iii-cloud::api']
  Object.assign(w.more, LOGS, {
    'iii-cloud::logs::said': (p: unknown) => answerSaid(p as Json),
    'iii-cloud::api': (p: Json, h: never) =>
      answerLog(String(p.path), (p.query ?? {}) as Json) ??
      other?.(p, h) ??
      answer(w.cloud, 'GET', String(p.path), (p.query ?? {}) as Json),
  })
  return w
}
const agent = (row: Json) => () =>
  withHands(worker(mended(false), { without: new Set() }), () => [row], { feed: () => feed([asked()]) })
const up = () => {
  const w = worker(rising())
  giveUp(w, inside())
  return w
}
const env = { id: 'cour-prod' }
const PAGES: [string, () => Worker, string, Json, (() => Promise<unknown>)?][] = [
  ['home', whole, 'root', {}],
  ['what needs you', whole, 'needs', {}],
  ['the week', whole, 'week', {}],
  ['the day', whole, 'day', {}],
  ['the versions', whole, 'versions', {}],
  ['the agents', agent(asking()), 'agents', {}],
  ['an agent that asks, with what it measured', agent(asking(MEASURED)), 'agent', { id: asking().id as string }],
  ['an agent at work', agent(watching()), 'agent', { id: watching().id as string }],
  ['an environment', whole, 'env', env],
  ['its deploys', whole, 'env', { ...env, tab: 'deploys' }],
  ['a version', whole, 'deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }],
  ['the way back', whole, 'back', { env: 'cour-prod' }],
  ['the way up', up, 'up', { project: 'shop', from: 'shop-stg', to: 'shop-prod' }],
  ['the log in short', whole, 'logs', env],
  ['two versions’ logs', whole, 'logs', env, () => show(host, 'Two versions')],
  ['one request', whole, 'request', { id: 'shop-prod', trace: ORDER, at: at(0, 15, 8, 11) }],
  ...['values', 'config', 'machines', 'speed', 'data', 'settings', 'domains'].map(
    (page): [string, () => Worker, string, Json] => [`its ${page}`, whole, page, env],
  ),
  ['a database', whole, 'store', { id: 'shop-prod', store: 'store-main' }],
  ['a machine', whole, 'machine', { ...env, group: 'live' }],
  ['who changed what', whole, 'activity', { project: 'courier' }],
  ['the computers', whole, 'computers', {}],
]
const ROOMS = {
  'a foldable': [{ ...FOLD, platform: 'android' }, 900],
  'an iPad on its side': [{ platform: 'ipados', windowClass: 'wide', width: 1122, height: 790 }, 1190],
} as const

describe.each(Object.entries(ROOMS))('on %s', (_, [room, wider]) => {
  it.each(
    PAGES,
  )('nothing that stands still is as wide as the page says it is: %s', async (_, make, page, params, then) => {
    host = await app(make(), { env: room })
    await host.mount(page, params as never)
    await host.tick(1500)
    if (then) {
      // Two pages of a log have no room side by side on a phone; where it isn’t offered there is nothing to try.
      if (!(host.prop('view', 'options') as string[]).includes('Two versions')) return
      await then()
      await host.tick(1500)
    }
    // It is really there, beside what stood near it.
    if (page === 'request') expect(host.findAll('near')).toHaveLength(room.platform === 'ipados' ? 1 : 0)
    expect(host.errors).toEqual([])
    expect(lost()).toEqual([])
    const was = widths()
    await host.env({ width: wider })
    expect(widths()).toEqual(was)
  })
})
