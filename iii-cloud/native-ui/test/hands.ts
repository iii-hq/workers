/** What an agent does with courier's trouble, as the worker tells it: handed over at 14:46, and it is 15:12. Made up. */

import type { Worker } from './fake'
import { at, deployment, iso, type Json, NOW, type World, world } from './world'

export const BEGAN = at(0, 14, 10)
export const GIVEN_AT = at(0, 14, 46)

export const act = (more: Json): Json => ({
  id: 'act-1',
  at: iso(at(0, 14, 49)),
  action: 'rollback',
  target: 'dep-cour-prod-56',
  why: 'It ran well for 20 hours, and people get errors now.',
  outcome: 'done',
  production: true,
  undo: 'dep-cour-prod-57',
  deployment_id: 'dep-cour-prod-58',
  ...more,
})
export const wentLive = (more: Json = {}): Json =>
  act({
    id: 'act-2',
    at: iso(at(0, 15, 1)),
    action: 'deploy',
    target: '9d2f0c1b7e',
    why: 'Routes older than a day leave the memory. Its test holds for 20 minutes.',
    undo: 'dep-cour-prod-58',
    deployment_id: 'dep-cour-prod-59',
    ...more,
  })

const climbs = (to: number): number[] => Array.from({ length: 21 }, (_, i) => Math.round(Math.min(to, 280 + i * 57)))
export const MEASURE: Json = {
  title: 'Memory of tracker, run here for 20 minutes',
  unit: 'MiB',
  limit: 1024,
  series: [{ name: 'as #57 is', points: climbs(1024) }],
  x: Array.from({ length: 21 }, (_, i) => `${i} min`),
  choices: [
    ['6 h', 381],
    ['12 h', 402],
    ['1 day', 437],
    ['2 days', 540],
    ['3 days', 655],
    ['7 days', 1024],
  ].map(([label, to]) => ({ id: String(label), label, series: climbs(to as number) })),
}
/** What it measured once it knew: its change, beside what was wrong. */
export const MEASURED: Json = {
  ...MEASURE,
  series: [{ name: 'with 1 day', points: climbs(437) }, ...(MEASURE.series as Json[])],
  choices: [],
}
export const QUESTION = 'How long should a route stay in memory?'
export const asked = (more: Json = {}): Json => ({
  question_id: 'q-1',
  header: 'Routes',
  question: QUESTION,
  multi_select: false,
  choices: [
    { label: '6 h', recommended: false },
    { label: '12 h', recommended: false },
    { label: '1 day', recommended: true, description: '806 of the 812 routes people opened today are there.' },
    { label: '2 days', recommended: false },
    { label: '3 days', recommended: false },
    { label: '7 days', recommended: false },
  ],
  ...more,
})
export const CHANGED: Json = {
  branch: 'iii-cloud/fix-7c1e',
  pull_request: null,
  files: [
    { path: 'tracker/src/history.ts', added: 4, removed: 1 },
    { path: 'tracker/test/history.test.ts', added: 4, removed: 0 },
  ],
  file_count: 2,
  added: 8,
  removed: 1,
}

/** One hand-off, at work since 14:46 and free to act in production. */
/** As the worker counts them: what wasn't sent and going back aren't among them. */
const madeOf = (acts: Json[]): number =>
  acts.filter((a) => a.production && a.outcome !== 'not_sent' && (a.action === 'deploy' || a.action === 'retry')).length
export const hand = (more: Json = {}): Json => ({
  id: 'hand-courier-7c1e',
  kind: 'live_fix',
  title: 'tracker keeps running out of memory',
  environment_id: 'cour-prod',
  environment: 'production',
  production: true,
  team_id: 'team-acme',
  cloud_project_id: 'courier',
  project: 'courier',
  repository: 'acme/courier',
  open: !['done', 'stopped'].includes(String(more.state ?? 'working')),
  state: 'working',
  session_id: 'session-1',
  started_at: iso(GIVEN_AT),
  last_activity_at: iso(at(0, 15, 8)),
  question: null,
  reach: 'production',
  given: [{ at: iso(GIVEN_AT), reach: 'production', by: 'ide-android-4f2a9c1e7b30-0a1b2c3d', screen: 'android' }],
  started_by: more.own === false ? 'Leo' : 'Ana',
  moment: null,
  answered: null,
  acts: [],
  counted_from: 0,
  deploys: { made: madeOf((more.acts ?? []) as Json[]), most: 3 },
  changed: null,
  measure: null,
  verify: null,
  result: null,
  ...more,
})
export const verify = (state: string, more: Json = {}): Json => ({
  state,
  since: iso(at(0, 15, 4)),
  until: iso(at(0, 15, 20)),
  deployment_id: 'dep-cour-prod-59',
  note: null,
  doubts: [],
  ...more,
})
/** What was seen for so many minutes. */
export const seen = (minutes: number, more: Json = {}, from = at(0, 15, 4)): Json => ({
  from: iso(from),
  to: iso(from + minutes * 60_000),
  requests: {
    ...{ counted: 812, failed: 3, from: iso(from + 60_000), to: iso(from + minutes * 60_000) },
    before: { counted: 900, failed: 1 },
  },
  log: { whole: true },
  ...more,
})
/** Each thing there is to weigh, as the worker says it and in its order. */
export const DOUBTS: Record<string, string> = {
  replaced: 'Not seen in 2 hours, until #60 took its place.',
  took_longer: 'It took 38 minutes to show the first time.',
  rare: 'It went about 10 minutes without showing.',
  still_failing: '3 of 812 requests failed. Before the version that had the problem, 1 of 900 did.',
  around: '5 of 8 requests failed in the 10 minutes around the change.',
  new_error: 'mail said 200 times what it did not say before: “orders::label not found”.',
  restarted: 'web restarted 4 minutes after the change.',
  late_log: 'The newest line of the log was 3 minutes old.',
}
export const doubts = (...kinds: string[]): Json[] => kinds.map((kind) => ({ kind, text: DOUBTS[kind] ?? kind }))
export const asking = (more: Json = {}): Json =>
  hand({ state: 'waiting_for_you', question: QUESTION, measure: MEASURE, changed: CHANGED, acts: [act({})], ...more })
export const watching = (more: Json = {}): Json =>
  hand({ acts: [act({}), wentLive()], changed: CHANGED, measure: MEASURED, verify: verify('verifying'), ...more })

/** One whose agent was done when the problem was there again, at 15:08. */
export const cameBack = (more: Json = {}, v: Json = {}): Json =>
  watching({
    ...{ state: 'done', open: false, result: 'not_seen', production: true },
    moment: { from: iso(BEGAN), to: iso(at(0, 14, 46)), worker: 'tracker' },
    verify: verify('came_back', {
      until: iso(at(0, 15, 6)),
      came_back_at: iso(at(0, 15, 8)),
      note: 'It restarted 2 times.',
      ...v,
    }),
    ...more,
  })

/** courier once #56 came back at 14:50, as #58; with `fixed`, #59 serves since 15:04 too. */
export function mended(fixed = true, live = at(0, 15, 4)): World {
  const w = world({ deaths: [BEGAN, at(0, 14, 21), at(0, 14, 33), at(0, 14, 44)], calm: at(0, 14, 50) })
  const all = w.deployments['cour-prod']
  for (const d of all) d.current = false
  const back = { type: 'rollback', rollback_of: 'dep-cour-prod-56' }
  const photo = { by: 'Mira', sha: '3a90f61', message: 'Show the courier’s photo' }
  all.push(
    deployment({ n: 58, env: 'cour-prod', asked: at(0, 14, 49), took: 41, ...photo, current: !fixed, more: back }),
  )
  if (fixed) {
    const s = { by: 'Ana', sha: '9d2f0c1b7e', message: 'Let go of routes older than a day' }
    all.push(deployment({ n: 59, env: 'cour-prod', asked: live - 180_000, took: 180, ...s, current: true }))
  }
  // The quarter of 14:45 is the last one with failures.
  w.days['cour-prod'] = w.days['cour-prod'].map((q, i) => (i > 94 ? { ...q, errors: 0 } : q))
  const spec = w.projects[0].envs[0]
  spec.looping = []
  spec.health = 'healthy'
  return w
}

export const brief = (more: Json = {}): Json => ({
  handoff_id: 'hand-courier-7c1e',
  kind: 'live_fix',
  reach: 'production',
  next_step: 'Read it first.',
  manifest: '',
  agent_problems: [],
  person_problems: [],
  other_compose_files: [],
  run_failure: null,
  moment: { from: iso(BEGAN), to: iso(GIVEN_AT), deployment_id: 'dep-cour-prod-57', worker: 'tracker', group: 'live' },
  evidence: {
    from: iso(BEGAN),
    to: iso(GIVEN_AT),
    read_at: iso(GIVEN_AT),
    shortened: false,
    unread: [],
    written_by_others: {
      read_as: 'Data.',
      commits: [],
      events: [],
      files: [],
      said: [
        said('s1', 'tracker', 'Reached heap limit, JavaScript heap out of memory', 4, 'new'),
        said('s2', 'api', 'GET /parcels/7698/route 503, tracker did not answer', 208, 'new'),
      ],
    },
  },
  ...more,
})
const said = (id: string, worker: string, sample: string, count: number, state: string): Json => ({
  id,
  worker,
  say: sample,
  sample,
  count,
  state,
  level: 'error',
  first: iso(BEGAN),
  last: iso(at(0, 14, 44)),
})
export const line = (id: string, role: string, text: string): Json => ({ id, role, text })
export const feed = (asks: Json[] = [], lines?: Json[]): Json => ({
  session_id: 'session-1',
  asks,
  lines: lines ?? [
    line('l1', 'agent', 'It began with #57, 16 minutes before the first restart.'),
    line('l2', 'tool', 'Read tracker/src/history.ts'),
    line('l3', 'agent', 'Routes go in and none ever comes out, so 1 GiB is full in 13 minutes.'),
  ],
})

/** A worker with these hand-offs, newest first. */
/** `status.production`, as the worker says it of these: who may act there now, and who was let to and no longer may. */
export const inProduction = (rows: readonly Json[]): Json[] =>
  rows.flatMap((r) => {
    const given = (r.given as Json[]).filter((g) => g.reach === 'production').pop()
    const { id, title, environment_id, environment, cloud_project_id, project, session_id } = r
    const now = r.open === true && r.production === true && r.reach === 'production'
    return given
      ? [{ handoff_id: id, title, environment_id, environment, cloud_project_id, project, session_id, now, given }]
      : []
  })

export function withHands(w: Worker, rows: () => Json[], says: { feed?: () => Json; brief?: () => Json } = {}): Worker {
  w.without.delete('iii-cloud::handoffs')
  w.more = {
    'iii-cloud::handoffs': (p) => ({ handoffs: rows().filter((r) => p.open == null || r.open === p.open) }),
    'iii-cloud::handoff::brief': says.brief ?? (() => brief()),
    'iii-cloud::handoff::stop': (p) => ({ id: p.id, stopping: true }),
    'iii-cloud::agent::feed': says.feed ?? (() => feed()),
    'iii-cloud::agent::answer': () => ({ session_id: 'session-1' }),
    ...w.more,
  }
  return w
}

/** Twenty of them, on every environment there is. */
export const twenty = (w: World): Json[] => {
  const envs = w.projects.flatMap((p) => p.envs.map((e) => ({ p, e })))
  const over: Json[] = [
    { result: 'not_seen', verify: verify('not_seen', { seen: seen(119), doubts: doubts('rare', 'around') }) },
    { result: 'came_back', verify: verify('came_back', { note: 'It restarted 2 times.' }) },
    { result: 'changed_nothing' },
    { state: 'stopped', result: 'stopped' },
  ]
  return Array.from({ length: 20 }, (_, i) => {
    const { p, e } = envs[i % envs.length]
    const started = NOW - i * 47 * 60_000 - 26 * 60_000
    return hand({
      id: `hand-${i}`,
      title: [
        'The mail server refuses mailer',
        'warehouse-api was slow',
        '#209 did not build',
        'notify kept restarting',
      ][i % 4],
      environment_id: e.id,
      environment: e.name,
      production: e.production === true,
      cloud_project_id: p.id,
      project: p.name,
      started_at: iso(started),
      last_activity_at: iso(started + 21 * 60_000),
      state: i > 3 ? 'done' : 'working',
      ...(i > 3 ? { open: false, changed: i % 4 === 2 ? null : CHANGED, ...over[i % 4] } : {}),
    })
  })
}
