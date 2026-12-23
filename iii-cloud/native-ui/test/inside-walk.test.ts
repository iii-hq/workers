/**
 * What is inside an environment, in every room and every state a person can
 * be in, with everything on it pressed: nothing breaks, nothing kept comes
 * out, nothing leads to a website or speaks of money, and a tap alone changes
 * nothing that serves.
 */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { recorded, wrote } from './acts'
import { computer, farm, giveComputers } from './computers'
import { app, aside, called, DESK, FOLD, greedy, nameless, tight, type Worker, worker } from './fake'
import { giveInside, inside, SECRET } from './inside'
import { bucket, postgres, queue, store } from './machines'
import { domain } from './settings'
import { aFile, LINK, nights } from './stores'
import { iso, type Json, MINUTE, NOW, status, world } from './world'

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
/** One of each thing an environment can keep, and each in another trouble. */
function everyStore() {
  const [of, t] = [inside(), iso(NOW - 3 * MINUTE)]
  of.stores['shop-prod'] = [
    postgres(t, 340, 400),
    postgres(t, 2, 20, { id: 'store-new', alias: LONG, status: 'planned', reading: null }),
    postgres(iso(NOW - 600 * MINUTE), 9, 20, { id: 'store-old', alias: 'old', read_only_since: t }),
    postgres(t, 2, 20, { id: 'store-turn', alias: 'turn', rotation: { state: 'stalled' } }),
    queue(t, 1234, 0),
    store('cache', 'state', [LONG], { memory_mib: 256 }),
    bucket(t, 40),
    store('theirs', 'database', [], {
      mode: 'external',
      credentials: null,
      connection: [{ name: 'X', status: 'missing' }],
    }),
  ].map((s) => ({ ...s, bindings: [{ environment_id: 'shop-prod', alias: s.alias, credential_id: `login-${s.id}` }] }))
  of.stored = { files: { 'store-main': aFile('ready', { bytes: 1 }) }, copies: { 'store-main': nights([1, 0.4]) } }
  const settings = {
    build_command: LONG.repeat(3),
    release: { worker: LONG, command: LONG },
    healthcheck: { path: '/' },
  }
  of.set.settings['shop-prod'] = { settings, pending: ['build_command', 'groups'], from_file: ['build'] }
  of.set.domains['shop-prod'] = [
    domain(`${LONG}.${LONG}.example`, 'pending_dns'),
    domain('a.example', 'verifying'),
    domain('b.example', 'failed'),
    domain('c.example', 'active'),
  ]
  return of
}
/** One of each state a computer can be in. */
const everyComputer = () =>
  farm({
    computers: [
      computer('studio'),
      computer(LONG.slice(0, 32), { by: 'Leo', state: 'stopped' }),
      computer('c', { state: 'starting' }),
      computer('d', {
        state: 'failed',
        failure: { code: 'PLAN_LIMIT_REACHED', message: 'Upgrade: https://cloud.example/plan' },
      }),
      computer('e', { state: 'stopping', by: null }),
    ],
  })
const whole = (more: Partial<Worker> = {}) => {
  const of = everyStore()
  of.record = [
    ...recorded(),
    wrote(NOW, 'Ana', null, 'team.plan_changed', 'Moved to the Pro plan: https://cloud.example/plan'),
  ]
  return giveComputers(giveInside(worker(world(), { without: new Set(), ...more }), of), everyComputer())
}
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
    ['data', { id }],
    ['settings', { id }],
  ]),
  ['machine', { id: 'cour-prod', group: 'live' }],
  ['machine', { id: 'cour-prod', group: 'iii' }],
  ['machine', { id: 'cour-prod', group: 'gone' }],
  ['store', { id: 'shop-prod', store: 'store-main' }],
  ['store', { id: 'shop-prod', store: 'store-media' }],
  ['store', { id: 'shop-prod', store: 'gone' }],
  ['domains', { id: 'shop-prod' }],
  ['domains', { id: 'cour-stg' }],
  ['activity', { project: 'courier' }],
  ['activity', { project: 'gone' }],
  ['computers', {}],
  ['computer-new', { team: 'team-acme' }],
]
/** Every environment where something differs, and the three that differ the most. */
const ALL = pagesOf(['cour-prod', 'cour-stg', 'shop-prod', 'supp-prod', 'docs-prod', 'nope'])
const SOME = pagesOf(['cour-prod', 'cour-stg', 'shop-prod'])
/** What a tap may ask for: what serves nobody until it is held, and a file or a copy, which change nothing. */
const DRAFT = /\/config\/draft|\/resources\/[^/]+\/(exports|backup)|\/domains\/[^/]+\/check$/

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
          expect(
            [...greedy(host), ...nameless(host), ...aside(host), ...(room === 'phone' ? tight(host) : [])],
            where,
          ).toEqual([])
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
          // Where nobody but the team looks, a value is taken away in two taps, and given again in one.
          const saved = called(host, 'iii-cloud::values::save').map((p) => String(p.environment_id))
          expect(
            saved.filter((id) => id.endsWith('-prod')),
            where,
          ).toEqual([])
          if (scene === 'an old worker') expect([written, saved], where).toEqual([[], []])
          expect(
            host.opened.filter((u) => !u.startsWith('https://github.com/') && u !== LINK),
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
