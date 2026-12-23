/**
 * What is inside an environment, in every room and every state a person can
 * be in, with everything on it pressed: nothing breaks, nothing kept comes
 * out, nothing leads to a website or speaks of money, and a tap alone changes
 * nothing that serves.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, DESK, FOLD, type Worker, worker } from './fake'
import { giveInside, inside, SECRET } from './inside'
import { type Json, status, world } from './world'

let host: TestHost
afterEach(() => host.dispose())

const LONG = 'a-very-long-name-that-somebody-gave-to-a-worker-in-a-hurry-1'
const CLOUD = /cloud\.example|cloud\.iii\.dev|console\.iii/
const MONEY = /[$€£]|\b(plans?|price|pricing|billing|invoice|upgrade|trial|tier|credits?)\b/i
/** Every text of what is drawn or was said. */
const words = (): string => {
  const out: string[] = []
  const walk = (n: unknown): void => {
    if (typeof n === 'string') out.push(n)
    else if (Array.isArray(n)) n.forEach(walk)
    else if (n && typeof n === 'object' && (n as { props?: Json }).props?.visible !== false)
      for (const [k, v] of Object.entries(n)) if (!/^(testTag|type|id|key|events|tone|icon|role|kind)$/.test(k)) walk(v)
  }
  walk([host.tree(), host.toasts, host.dialogs, host.menus])
  return out.filter((t) => t !== '$item' && !t.startsWith('$item.')).join('\n')
}
function buttons(): string[] {
  const out: string[] = []
  const walk = (n: ReturnType<TestHost['tree']>) => {
    if (!n || n.props?.visible === false) return
    const tag = n.props?.testTag
    if (typeof tag === 'string' && /press/.test(JSON.stringify(n.props?.events ?? ''))) out.push(tag)
    for (const all of Object.values(n.slots ?? {})) for (const c of all) walk(c)
  }
  walk(host.tree())
  return [...new Set(out)]
}
const connection = (more: Json): Json => status({ connection: { ...(status().connection as Json), ...more } })
const whole = (more: Partial<Worker> = {}) => giveInside(worker(world(), { without: new Set(), ...more }), inside())
const refusing = (code: number, ends: string[]) => {
  const w = whole()
  for (const end of ends)
    w.cloud.refused[end] = {
      status: code,
      code: 'PLAN_LIMIT_REACHED',
      message: 'Upgrade at https://cloud.example/plan',
    }
  return w
}
const SCENES: Record<string, () => Worker> = {
  everything: () => whole(),
  'an old worker': () => whole({ status: { ...status(), can: ['iii-cloud::api', 'iii-cloud::status'] } }),
  'signed out': () => whole({ status: connection({ status: 'signed_out', user: null, teams: [] }) }),
  'a member of the team': () => {
    const teams = ((status().connection as Json).teams as Json[]).map((t) => ({ ...t, role: 'member' }))
    return whole({ status: connection({ teams }) })
  },
  'iii cloud down': () => refusing(503, ['/projects/summary']),
  'the inside refused': () =>
    refusing(409, ['/config', '/machines', '/resources', '/variables', '/traffic', '/usage', '/logs', '/activity']),
  'an engine that went away': () => {
    const w = whole()
    w.more['iii-cloud::api'] = () => {
      throw new HostError('disconnected', 'The engine is not connected')
    }
    return w
  },
  'long names': () => {
    const w = whole()
    w.cloud.projects[0].name = LONG
    for (const p of w.cloud.projects) for (const e of p.envs) if (!e.production) e.name = LONG.slice(0, 40)
    return w
  },
}
const pagesOf = (envs: string[]): [string, Json][] => [
  ...envs.flatMap((id): [string, Json][] => [
    ['values', { id }],
    ['config', { id }],
    ['machines', { id }],
    ['speed', { id, at: 0 }],
  ]),
  ['machine', { id: 'cour-prod', group: 'live' }],
  ['machine', { id: 'cour-prod', group: 'iii' }],
  ['machine', { id: 'cour-prod', group: 'gone' }],
]
/** Every environment where something differs, and the three that differ the most. */
const ALL = pagesOf(['cour-prod', 'cour-stg', 'shop-prod', 'supp-prod', 'docs-prod', 'nope'])
const SOME = pagesOf(['cour-prod', 'cour-stg', 'shop-prod'])
/** What a tap may ask for: the draft of the configuration serves nobody until it is held. */
const DRAFT = /\/config\/draft/

describe('the inside of an environment', () => {
  for (const [scene, make] of Object.entries(SCENES))
    for (const [room, env] of Object.entries({ phone: {}, fold: FOLD, desk: DESK }))
      it(`holds: ${scene}, on a ${room}`, async () => {
        for (const [i, [page, params]] of (/^everything|refused$/.test(scene) ? ALL : SOME).entries()) {
          const where = `${page} ${JSON.stringify(params)}`
          if (i) host.dispose()
          host = await app(make(), { env })
          await host.mount(page, params as never)
          await host.tick(400)
          expect(words().length, where).toBeGreaterThan(0)
          const pressed = new Set<string>()
          for (let round = 0; round < 40; round++) {
            const next = buttons().find((tag) => !pressed.has(tag))
            if (!next) break
            pressed.add(next)
            await host.press(next).catch(() => undefined)
            await host.tick(50)
            const all = words()
            expect(all, `${where}, ${next}`).not.toMatch(CLOUD)
            expect(all, `${where}, ${next}`).not.toMatch(MONEY)
            expect(all, `${where}, ${next}`).not.toMatch(/undefined|NaN|\[object|—|(^|\s)-\d+ (more|of|request|time)/)
            while (host.deck.length > 1) await host.back()
          }
          const written = called(host, 'iii-cloud::api::write').map((p) => String(p.path))
          expect(
            written.filter((p) => p.includes('-prod/') && !DRAFT.test(p)),
            where,
          ).toEqual([])
          if (scene === 'an old worker') expect(written, where).toEqual([])
          expect(called(host, 'iii-cloud::values::save'), where).toEqual([])
          expect(
            host.opened.filter((u) => !u.startsWith('https://github.com/')),
            where,
          ).toEqual([])
          expect([host.exceptions, host.violations], where).toEqual([[], []])
          const kept = JSON.stringify([host.tree(), host.toasts, host.logs, host.clipboard, [...host.storage.values()]])
          expect(kept, where).not.toContain(SECRET)
        }
      })
})

describe('a worker that can’t write', () => {
  it('has no way back to a version, nor to stop one that is going live', async () => {
    host = await app(SCENES['an old worker']())
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(300)
    expect(host.findAll('requests').length).toBeGreaterThan(0)
    expect(host.findAll('back:cour-prod')).toEqual([])
    // Nor is one promised in words.
    expect(host.findAll('back-line')).toEqual([])
    host.dispose()
    host = await app(SCENES['an old worker']())
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(300)
    expect(host.findAll('back-title').length).toBe(1)
    expect(host.findAll('hold-back')).toEqual([])
    host.dispose()
    host = await app(SCENES['an old worker']())
    await host.mount('env', { id: 'cour-prod', tab: 'deploys' })
    await host.tick(300)
    expect(host.findAll('turns').length).toBe(1)
    expect(host.findAll('go-back')).toEqual([])
    host.dispose()
    host = await app(SCENES['an old worker']())
    await host.mount('deploy', { env: 'shop-prod', id: 'dep-shop-prod-214' })
    await host.tick(300)
    expect(host.findAll('cancel:dep-shop-prod-214')).toEqual([])
  })
})
