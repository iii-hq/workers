/** Every page, and every state a person can be in, for the tests that open all of them. */
import { HostError } from '@iii-dev/native-ui/testing'
import { recorded, wrote } from './acts'
import { ENV, giveBegin, put } from './begin'
import { computer, farm, giveComputers } from './computers'
import { type Worker, worker } from './fake'
import { asked, asking, feed, mended, watching, withHands } from './hands'
import { giveInside, inside } from './inside'
import { bucket, postgres, queue, store } from './machines'
import { domain } from './settings'
import { aFile, nights } from './stores'
import { iso, type Json, MINUTE, NOW, status, world } from './world'

export const SIGN_IN = 'https://cloud.example/device'
const connection = (more: Json): Json => status({ connection: { ...(status().connection as Json), ...more } })

// ── Outside of an environment ───────────────────────────────────────────────

export const SCENES: Record<string, () => Worker> = {
  'agents at work': () =>
    withHands(worker(mended(false), { without: new Set() }), () => [asking(), watching({ id: 'hand-2' })], {
      feed: () => feed([asked()]),
    }),
  everything: () => worker(world(), { without: new Set() }),
  'an old worker': () => worker(world(), { status: { ...status(), can: [] } }),
  'signed out': () => worker(world(), { status: connection({ status: 'signed_out', user: null, teams: [] }) }),
  'one key': () => worker(world(), { status: connection({ method: 'api_key' }) }),
  'a code to type': () =>
    worker(world(), {
      status: connection({
        status: 'waiting',
        teams: [],
        device: { user_code: 'ABCD-1234', verification_uri: SIGN_IN, expires_at: '2026-12-18T18:27:00Z' },
      }),
    }),
  'a new project': () => {
    const w = giveBegin(worker(world()))
    put(w.cloud)
    return w
  },
  refused: () => {
    const w = worker(world())
    w.cloud.refused['/projects/summary'] = {
      status: 409,
      code: 'ELSEWHERE',
      message: 'Do it on the website: https://cloud.example/acme. Or open the console.',
    }
    return w
  },
  'everything else refused': () => {
    const w = worker(world(), { without: new Set() })
    for (const end of ['/deployments', '/health', '/logs', '/commits', '/activity', '/machines', '/traffic'])
      w.cloud.refused[end] = { status: 409, code: 'ELSEWHERE', message: 'See https://cloud.example/acme for it.' }
    w.more['iii-cloud::api::write'] = () => ({
      status: 409,
      body: { error: { code: 'ELSEWHERE', message: 'Open https://cloud.example/acme/production to do it.' } },
    })
    return w
  },
}
export const PAGES: [string, Json][] = [
  ['root', {}],
  ['needs', {}],
  ['week', {}],
  ['day', {}],
  ['agents', {}],
  ['agent', { id: 'hand-courier-7c1e' }],
  ['agent', { id: 'hand-2' }],
  ['versions', {}],
  ...['cour-prod', 'cour-stg', 'supp-prod', 'shop-prod', 'shop-dev', 'nope'].map((id): [string, Json] => [
    'env',
    { id },
  ]),
  ...['cour-prod', 'shop-prod', 'shop-dev'].map((id): [string, Json] => ['env', { id, tab: 'deploys' }]),
  ...[209, 212, 214, 1].map((n): [string, Json] => ['deploy', { env: 'shop-prod', id: `dep-shop-prod-${n}` }]),
  ['deploy', { env: 'supp-prod', id: 'dep-supp-prod-88' }],
  ['back', { env: 'cour-prod' }],
  ['back', { env: 'shop-prod' }],
  ['code', { env: 'cour-prod' }],
  ['new', {}],
  ['env', { id: ENV }],
]

// ── Inside of one ───────────────────────────────────────────────────────────

const LONG = 'a-very-long-name-that-somebody-gave-to-a-worker-in-a-hurry-1'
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
export const INSIDE: Record<string, () => Worker> = {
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
/** All of them only where a page has something to show in each, or is refused all of it. */
export const pagesIn = (scene: string): [string, Json][] => (/^everything|refused$/.test(scene) ? ALL : SOME)
