/** Who did what in a project, with what broke on the same thread: from iii cloud's record, its versions and the requests. */
import { describe, expect, it } from 'vitest'
import {
  type Act,
  type Bars,
  type Deployment,
  type Env,
  readActivity,
  readDeployment,
  type Vitals,
} from '../src/model/api'
import type { State } from '../src/model/day'
import {
  afterText,
  aroundOf,
  type Event,
  headOf,
  KEYS,
  lineOf,
  only,
  peopleOf,
  type Seen,
  settingsText,
  sinceOf,
  threadOf,
  told,
  withPage,
} from '../src/model/thread'
import { HOUR, MINUTE } from '../src/model/words'
import { olderActs, pageOfActs, recorded, wrote } from './acts'
import { at, deployment, type Json, NOW } from './world'

const acts = (of: Json[]): Act[] => readActivity({ entries: of }) ?? []
const env = (id: string, more: Partial<Env> = {}): Env =>
  ({
    id,
    name: id === 'cour-prod' ? 'production' : 'staging',
    project: 'courier',
    projectId: 'courier',
    production: id === 'cour-prod',
    status: 'active',
    health: null,
    startFailure: null,
    bars: { from: NOW - 24 * HOUR, every: HOUR, requests: [], errors: [], timed: null, quick: null, asOf: null },
    current: null,
    latest: null,
    ...more,
  }) as Env
const ship = (n: number, asked: number, by: string, more: Json = {}): Deployment =>
  readDeployment(
    deployment({ n, env: 'cour-prod', asked, took: 180, by, sha: 'c41d9e2', message: `Change ${n}`, more }),
  ) as Deployment
/** A day by the quarter of an hour that fails from `bad` on, to `until`. */
const day = (bad: number | null, until = NOW): Bars => {
  const from = NOW - 24 * HOUR
  const requests = Array.from({ length: 96 }, () => 100)
  return {
    from,
    every: 15 * MINUTE,
    requests,
    errors: requests.map((_, i) => {
      const t = from + i * 15 * MINUTE
      return bad !== null && t + 15 * MINUTE > bad && t < until ? 9 : 0
    }),
    timed: null,
    quick: null,
    asOf: NOW,
  }
}
const PROD = env('cour-prod')
const STG = env('cour-stg')
const seen = (more: Partial<Seen> = {}): Seen => ({
  envs: [PROD, STG],
  acts: acts(recorded()),
  since: null,
  known: (id) =>
    id === 'cour-prod' ? { deployments: [ship(57, at(0, 13, 51), 'Leo'), ship(56, at(-1, 17, 42), 'Mira')] } : {},
  state: () => 'well',
  ...more,
})
const failing = (began: number, more: Partial<Seen> = {}): Seen => ({
  ...seen(),
  known: (id) => ({ ...seen().known(id), ...(id === 'cour-prod' ? { bars: day(began), vitals: null } : {}) }),
  state: (e) => (e.id === 'cour-prod' ? 'failing' : 'well') as State,
  ...more,
})
const titles = (all: readonly Event[]) => all.map((e) => e.title)

describe('the thread of a project', () => {
  it('has each change once, the newest first, with who made it', () => {
    const all = threadOf(seen())
    expect(all.map((e) => [e.title, e.text, e.who?.name ?? null, e.env])).toEqual([
      ['#57 went live', 'Change 57', 'Leo', 'cour-prod'],
      ['Stopped staging', 'By hand', 'Leo', 'cour-stg'],
      ['#56 went live', 'Change 56', 'Mira', 'cour-prod'],
      ['New settings', 'Version 9', 'Ana', 'cour-prod'],
      ['3 values were set', 'REGION, PUSH_KEY and MAPS_KEY', 'Ana', 'cour-prod'],
      ['Restarted app', null, 'the key ci', 'cour-prod'],
      ['Added the domain go.courier.example', null, 'Mira', 'cour-prod'],
    ])
    expect(all[0].at).toBe(at(0, 13, 54))
    expect(all[3].version).toBe(9)
  })
  it('knows a version that iii cloud lists no more by its record alone', () => {
    const all = threadOf(seen({ known: () => ({}) }))
    expect(titles(all).slice(0, 3)).toEqual(['#57 went live', 'Stopped staging', '#56 went live'])
    expect(all[0].deployment).toBe(null)
  })
  it('says how a version that didn’t go live ended, and leaves out one that was passed by', () => {
    const over = (status: string, more: Json = {}) => ship(58, at(0, 14), 'Leo', { status, ...more })
    const say = (d: Deployment) => {
      const [e] = threadOf(seen({ acts: [], known: (id) => (id === 'cour-prod' ? { deployments: [d] } : {}) }))
      return e && [e.what, e.title, e.text]
    }
    const error = { stage: 'build', worker: 'api', code: 'BUILD_FAILED', hint: 'x', action: null }
    expect(say(over('failed', { error }))).toEqual(['failed', '#58 didn’t go live', 'api didn’t build'])
    expect(say(over('canceled'))).toEqual(['other', '#58 was stopped on its way', 'Change 58'])
    expect(say(over('in_progress'))).toEqual(['coming', '#58 is on its way', 'Change 58'])
    expect(say(over('needs_action'))).toEqual(['coming', '#58 waits for an answer', 'Change 58'])
    expect(say(over('replaced'))).toBeUndefined()
  })
  it('doesn’t tell a version older than what was read of the record: others may be missing around it', () => {
    expect(titles(threadOf(seen({ acts: acts(recorded().slice(0, 3)), since: at(-1, 18) })))).toEqual([
      '#57 went live',
      'Stopped staging',
    ])
  })
  it('says once that iii cloud did what somebody asked, and says it where nobody did', () => {
    const alone = acts([wrote(at(-1, 18, 31), 'cloud', 'cour-stg', 'environment.stopped', 'Stopped staging.')])
    const [e] = threadOf(seen({ acts: alone, known: () => ({}) }))
    expect([e.title, e.text, e.who]).toEqual(['Stopped staging', 'By iii cloud', null])
  })
})

describe('an entry of the record', () => {
  const say = (type: string, summary: string, by: Parameters<typeof wrote>[1] = 'Ana', e: Env | undefined = PROD) =>
    told(acts([wrote(NOW, by, 'cour-prod', type, summary)])[0], e)
  it('is told in this app’s words, or in iii cloud’s without the environment that stands beside it', () => {
    expect(say('config.apply', 'Restored config version 3 as version 10.')).toMatchObject({
      title: 'Settings back to version 3',
      version: 10,
    })
    expect(say('group.restart', 'Restarted the engine of production.')?.title).toBe('Restarted iii')
    expect(say('environment.update', 'Changed the branch of production.')?.title).toBe('Changed the branch')
    expect(say('project.create', 'Imported acme/courier as courier.', 'Ana', undefined)?.title).toBe(
      'Imported acme/courier as courier',
    )
    expect(say('environment.start_failed', 'Could not start production.', 'cloud')).toMatchObject({ what: 'failed' })
  })
  it('is nothing where it changed nothing', () => {
    expect(say('config.draft_update', 'Edited the config draft: http (timeout_ms).')).toBe(null)
    expect(say('deployment.start', 'Deployment 57 started.')).toBe(null)
    expect(say('something.new', '')).toBe(null)
    // iii cloud answers the type where it has no sentence.
    expect(say('something.new', 'something.new')).toBe(null)
  })
  it('says nothing of what is paid, and nobody’s address', () => {
    expect(say('team.update', 'Pay for a bigger plan.')).toMatchObject({
      title: 'A change of the team’s',
      text: 'Ask an owner of the team.',
    })
    expect(say('team.update', 'Moved the team to a bigger plan.')?.title).toBe('A change of the team’s')
    expect(say('team.plan_changed', 'Moved to Large.', 'cloud')?.title).toBe('A change of the team’s')
    // Iii cloud's plan of a deploy is another thing.
    expect(say('manifest.update', 'Read the plan of worker-compose.yaml again.')?.title).toBe(
      'Read the plan of worker-compose.yaml again',
    )
    expect(say('support.ended', 'help@iii.example ended support access.')?.title).toBe('somebody ended support access')
    const [act] = acts([
      {
        id: 'x',
        at: '2026-12-18T10:00:00Z',
        actor: { type: 'user', id: 'u', name: 'ana@acme.example' },
        type: 'a.b',
        summary: 'X',
      },
    ])
    expect(act.who).toBe('ana')
  })
})

describe('what broke', () => {
  it('stands on the thread, and says what was changed right before it', () => {
    const all = threadOf(failing(at(0, 14, 15)))
    expect(titles(all).slice(0, 2)).toEqual(['1 request in 11 fails', '#57 went live'])
    expect(afterText(all[0], all)).toBe('18 minutes after Leo’s #57')
    expect(headOf(all, [PROD, STG], failing(0).state, NOW)).toMatchObject({
      title: 'It began 18 minutes after Leo’s #57',
      text: '1 request in 11 fails in production',
    })
  })
  it('counts the times a worker left since then, from the first of them', () => {
    const events = [15, 14.5, 14.17, 9].map((h) => ({
      at: at(0) + h * HOUR,
      type: 'crashloop',
      group: 'live',
      worker: 'tracker',
      detail: 'exit code 134',
    }))
    const vitals = { at: NOW, status: 'degraded', engine: 'ready', workers: [], events } as unknown as Vitals
    const s = failing(at(0, 14, 15))
    const e = threadOf({
      ...s,
      envs: [env('cour-prod', { health: { status: 'degraded', at: NOW, looping: ['tracker'], old: false } }), STG],
      known: (id) => ({ ...s.known(id), ...(id === 'cour-prod' ? { vitals } : {}) }),
    })[0]
    expect([e.title, e.text, e.times.length]).toEqual([
      'tracker keeps running out of memory',
      '3 restarts, 1 request in 11 fails',
      3,
    ])
    expect(e.at).toBe(at(0) + 14.17 * HOUR)
  })
  it('names no change that is hours away, of another environment, or that comes later', () => {
    const s = failing(at(0, 5))
    const all = threadOf({
      ...s,
      acts: [
        ...s.acts,
        ...acts([wrote(at(0, 4, 50), 'Leo', 'cour-stg', 'group.restart', 'Restarted group app of staging.')]),
      ],
    })
    const trouble = all.find((e) => e.what === 'trouble') as Event
    expect(trouble.after).toBe(null)
    expect(headOf(all, [PROD, STG], s.state, NOW)).toMatchObject({
      title: '1 request in 11 fails',
      text: 'Nothing was changed in production in the hours before',
    })
  })
  it('is told when it is over too, and for how long it went', () => {
    const s = seen({
      known: (id) => ({
        ...seen().known(id),
        ...(id === 'cour-prod' ? { bars: day(at(0, 14, 15), at(0, 14, 45)) } : {}),
      }),
    })
    const all = threadOf(s)
    expect([all[0].title, all[0].text]).toEqual(['1 request in 11 failed', 'For 45 minutes'])
    expect(headOf(all, [PROD, STG], s.state, NOW)).toEqual({
      title: 'It failed for 45 minutes, and works again',
      text: '1 request in 11 failed in production, from 18 minutes after Leo’s #57',
      trouble: null,
    })
  })
  it('is the title without a time where nobody knows since when', () => {
    const down = env('cour-prod', { health: { status: 'down', at: NOW, looping: [], old: false } })
    const s = seen({ envs: [down], state: () => 'failing' })
    const [e] = threadOf(s)
    expect([e.at, e.title]).toEqual([null, 'It doesn’t answer'])
    expect(headOf([e], [down], s.state, NOW)).toMatchObject({ title: 'It doesn’t answer', text: null })
  })
  it('says that nothing did only where every environment was read', () => {
    const all = threadOf(seen())
    expect(headOf(all, [PROD, STG], () => 'well', NOW)).toMatchObject({
      title: '3 changes in the last day',
      text: 'Nothing broke.',
    })
    const text = (of: Record<string, State>) => headOf(all, [PROD, STG], (e) => of[e.id] ?? 'well', NOW).text
    expect(text({ 'cour-stg': 'unread' })).toBe('How it is now isn’t known: Staging.')
    expect(text({ 'cour-prod': 'part', 'cour-stg': 'part' })).toBe('Only partly up: Production and staging.')
    expect(text({ 'cour-prod': 'failing', 'cour-stg': 'unread' })).toBe('Something fails now: Production.')
    const old = all.filter((e) => (e.at ?? NOW) < at(-1, 12))
    expect(headOf(old, [PROD], () => 'well', NOW).title).toBe('Nothing was changed in the last day')
    expect(headOf([], [PROD], () => 'well', NOW).title).toBe('Nobody changed anything yet')
    // What never got there changed nothing.
    const failed = [{ ...all[0], what: 'failed' as const }, ...old]
    expect(headOf(failed, [PROD], () => 'well', NOW).title).toBe('Nothing was changed in the last day')
  })
})

describe('who did it', () => {
  it('has the people first and all the keys as one, and what broke stays whoever is chosen', () => {
    const all = threadOf(failing(at(0, 14, 15)))
    expect(peopleOf(all).map((p) => [p.name, p.count])).toEqual([
      ['Ana', 2],
      ['Leo', 2],
      ['Mira', 2],
      ['Keys', 1],
    ])
    expect(titles(only(all, 'user-ana'))).toEqual(['1 request in 11 fails', 'New settings', '3 values were set'])
    expect(titles(only(all, KEYS))).toEqual(['1 request in 11 fails', 'Restarted app'])
    expect(only(all, null)).toHaveLength(all.length)
  })
})

describe('what a settings version changed', () => {
  const change = (key: string, before: unknown, after: unknown, worker = 'http') =>
    ({ worker, key, before, after }) as never
  it('is said with both values, and never a secret’s', () => {
    expect(settingsText([change('timeout_ms', 5000, 8000)], 9)).toEqual({
      title: 'timeout_ms 5000 → 8000',
      text: 'http, settings version 9',
    })
    expect(settingsText([change('push.api_key', 'sk_old', 'sk_new', 'notify')], 9)?.title).toBe('push.api_key changed')
    expect(settingsText([change('a', 1, 2), change('b', 1, 2, 'api')], 9)).toEqual({
      title: '2 settings changed',
      text: 'a and b. http and api, settings version 9',
    })
    expect(settingsText([], 9)).toBe(null)
  })
})

describe('the pages of the record', () => {
  const page = (all: Json[], cursor?: string) => {
    const p = pageOfActs(all, cursor)
    return { acts: acts(p.entries as Json[]), next: p.next_cursor as string | null }
  }
  const all = [...recorded(), ...olderActs(120)]
  it('go on from where they were, and say how far back they reach', () => {
    const one = withPage(null, page(all), false)
    expect([one.acts.length, one.next]).toEqual([50, '50'])
    expect(sinceOf(one)).toBe(one.acts[49].at)
    const two = withPage(one, page(all, '50'), true)
    expect([two.acts.length, two.next]).toEqual([100, '100'])
    const end = withPage(two, page(all, '100'), true)
    expect([end.acts.length, sinceOf(end)]).toEqual([all.length, null])
  })
  it('keep the older ones when the newest is read again', () => {
    const two = withPage(withPage(null, page(all), false), page(all, '50'), true)
    const news = [wrote(NOW, 'Ana', 'cour-prod', 'group.restart', 'Restarted group app of production.'), ...all]
    const three = withPage(two, page(news), false)
    expect([three.acts.length, three.next]).toEqual([101, '100'])
    expect(withPage(two, page(all), false)).toBe(two)
    // So much was done meanwhile that what is between is missing: from the newest again.
    const many = Array.from({ length: 60 }, (_, i) =>
      wrote(NOW - i, 'Leo', 'cour-stg', 'group.restart', `Restarted group g${i} of staging.`),
    )
    expect(withPage(two, page([...many, ...all]), false).acts).toHaveLength(50)
  })
})

describe('the requests around a change', () => {
  it('are the same time on both sides, and say how it went on', () => {
    const live = at(0, 12, 3)
    expect(aroundOf(live, day(null), null)).toMatchObject({ went: 'well' })
    expect(aroundOf(live, day(null), null)?.bars.requests).toHaveLength(13)
    expect(aroundOf(live, day(at(0, 12, 20)), null)?.went).toBe('failed')
    expect(aroundOf(live, day(at(0, 10)), null)?.went).toBe('still')
    expect(aroundOf(live, day(at(0, 10), at(0, 12, 5)), null)?.went).toBe('mended')
  })
  it('say nothing yet of what was only now, and come from the week for what is older than the day', () => {
    expect(aroundOf(NOW - MINUTE, day(null), null)?.went).toBe(null)
    const week: Bars = {
      ...day(null),
      from: NOW - 168 * HOUR,
      every: 2 * HOUR,
      requests: Array(84).fill(500),
      errors: Array(84).fill(0),
    }
    expect(aroundOf(at(-3, 12), day(null), week)?.bars.every).toBe(2 * HOUR)
    expect(aroundOf(at(-3, 12), day(null), null)).toBe(null)
    expect(aroundOf(at(0, 12), { ...day(null), requests: Array(96).fill(0) }, null)).toBe(null)
  })
})

describe('an entry by itself, in a line', () => {
  const line = (type: string, summary: string) => lineOf(acts([wrote(NOW, 'Ana', 'cour-prod', type, summary)])[0], PROD)
  it('says that a version was sent, and the others as the thread does', () => {
    expect(line('deployment.create', 'Started deployment 57 of c41d9e2.')).toBe('Sent #57')
    expect(line('secret.set', 'Set the secret MAPS_KEY in production.')).toBe('MAPS_KEY was set')
    expect(line('config.draft_update', 'Edited the config draft: http (timeout_ms).')).toBe(
      'Edited the config draft: http (timeout_ms)',
    )
  })
})
