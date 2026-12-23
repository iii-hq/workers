/** What the screens say, from what iii cloud answers: every rule is a pure function. */

import { inflateSync } from 'node:zlib'
import { describe, expect, it } from 'vitest'
import {
  type Bars,
  type Deployment,
  type Env,
  type Project,
  readCommits,
  readDeployment,
  readDeployments,
  readGroups,
  readLook,
  readSummary,
  readTraffic,
  readUsage,
  readVitals,
} from '../src/model/api'
import { badStretches, beganAt, failingNow, heightOf, lastHours, stateOf, stories, thenSaid } from '../src/model/day'
import { readLines } from '../src/model/logs-lines'
import { around, foldLines, fullest, happenedIn, killedAt, momentAt } from '../src/model/moment'
import { headline, missingOf, needsOfAll, troubleDetail, troubleOf } from '../src/model/needs'
import { picture } from '../src/model/png'
import { BOX, edgeOf } from '../src/model/release'
import { reuse } from '../src/model/same'
import { crossing } from '../src/model/up'
import { aheadOf, inOrder, movedOn, placeOf, readyOf, servedAt, skipped, wayBack } from '../src/model/versions'
import { lasting, needsOf, shareText, speaksOfMoney, why } from '../src/model/words'
import {
  answer,
  at,
  DAY_FROM,
  deployment,
  HOUR,
  type Json,
  MINUTE,
  NOW,
  status,
  TEAM,
  type World,
  world,
} from './world'

const get = (w: World, path: string, query: Json = {}): unknown =>
  answer(w, 'GET', `/teams/${TEAM.id}${path}`, query).body
const projectsOf = (w: World): Project[] => [...(readSummary(get(w, '/projects/summary'), TEAM)?.projects ?? [])]
const envOf = (w: World, id: string): Env =>
  projectsOf(w)
    .flatMap((p) => p.envs)
    .find((e) => e.id === id) as Env
const projectOf = (w: World, id: string): Project => projectsOf(w).find((p) => p.id === id) as Project
const read = (w: World, env: string) => ({
  bars: readTraffic(get(w, `/environments/${env}/traffic`)) as Bars,
  vitals: readVitals(get(w, `/environments/${env}/health`)),
  deployments: readDeployments(get(w, `/environments/${env}/deployments`)),
})
const commitsOf = (w: World, env: string) => readCommits(get(w, `/environments/${env}/commits`))
/** A day of quarters, from what each had: [requests, errors]. */
const day = (...quarters: [number, number][]): Bars => ({
  from: NOW - quarters.length * 15 * MINUTE,
  every: 15 * MINUTE,
  requests: quarters.map((q) => q[0]),
  errors: quarters.map((q) => q[1]),
  timed: null,
  quick: null,
  asOf: NOW,
})
const FINE: [number, number] = [500, 0]
const BAD: [number, number] = [500, 50]

describe('when it began', () => {
  it('is the first restart around the first failing quarter, to the minute', () => {
    const w = world()
    const { bars, vitals } = read(w, 'cour-prod')
    expect(beganAt(bars, vitals)).toBe(at(0, 14, 10))
    expect(beganAt(bars, null)).toBe(at(0, 14))
    // Not answered yet: a first guess would be another hour, and maybe another version, a second later.
    expect(beganAt(bars, undefined)).toBeNull()
  })
  it('is nothing when nothing fails, or when what failed is over', () => {
    expect(beganAt(day(FINE, FINE), null)).toBeNull()
    expect(failingNow(day(BAD, BAD, FINE, FINE))).toBeNull()
    expect(badStretches(day(BAD, BAD, FINE, FINE))).toHaveLength(1)
  })
  it('goes on through the newest quarter, which is still being counted', () => {
    expect(failingNow(day(FINE, BAD, [3, 0]))).not.toBeNull()
    expect(failingNow(day(FINE, BAD, [400, 0]))).toBeNull()
  })
  it('does not take a stray error, or a small share, for a failure', () => {
    expect(badStretches(day([20, 4]))).toEqual([])
    expect(badStretches(day([10_000, 60]))).toEqual([])
    expect(failingNow(day([1000, 20]))).toBeNull()
  })
})

describe('how an environment is', () => {
  it('says each of the eight', () => {
    const w = world()
    const said = Object.fromEntries(
      projectsOf(w).flatMap((p) => p.envs.map((e) => [e.id, stateOf(e, read(w, e.id).bars)])),
    )
    expect(said).toEqual({
      'cour-prod': 'failing',
      'cour-stg': 'stopped',
      'docs-prod': 'well',
      'shop-prod': 'going',
      'shop-stg': 'well',
      'shop-dev': 'well',
      'supp-prod': 'waits',
      'supp-stg': 'well',
    })
  })
  it('is not known when nobody says how it is, and never well by itself', () => {
    const w = world()
    w.projects[3].envs[0].health = null
    expect(stateOf(envOf(w, 'docs-prod'))).toBe('unread')
  })
  it('gives a version that just went live the time to be looked at', () => {
    const w = world()
    const dev = w.projects[2].envs[2]
    dev.health = 'down'
    w.deployments['shop-dev'] = [
      deployment({ ...ONE, env: 'shop-dev', asked: NOW - 4 * MINUTE, took: 200, current: true }),
    ]
    expect(stateOf(envOf(w, 'shop-dev'))).toBe('unread')
    w.deployments['shop-dev'][0].finished_at = new Date(NOW - 10 * MINUTE).toISOString()
    expect(stateOf(envOf(w, 'shop-dev'))).toBe('failing')
  })
  it('is empty before its first version, and failing when nothing answers', () => {
    const w = world()
    w.deployments['shop-dev'] = []
    w.projects[1].envs[1].health = 'down'
    expect(stateOf(envOf(w, 'shop-dev'))).toBe('empty')
    expect(stateOf(envOf(w, 'supp-stg'))).toBe('failing')
  })
})

describe('what needs me', () => {
  const kinds = (w: World, agents: Parameters<typeof needsOfAll>[1] = []) =>
    needsOfAll(projectsOf(w), agents, (id) => read(w, id)).map((n) => `${n.kind} ${n.env.id}`)
  const asks = {
    handoff: 'h1',
    session: 's1',
    environmentId: 'shop-stg',
    state: 'waiting_for_you',
    question: 'Which currency?',
    acts: [],
    since: NOW,
  } as never

  it('comes in the order it matters', () => {
    const w = world()
    expect(kinds(w)).toEqual(['failing cour-prod', 'held supp-prod'])
    // An agent's question comes after production, and before another environment that breaks.
    w.projects[1].envs[1].health = 'down'
    w.deployments['shop-prod'] = w.deployments['shop-prod'].filter((d) => d.status !== 'in_progress')
    expect(kinds(w, [asks])).toEqual([
      'failing cour-prod',
      'held supp-prod',
      'question shop-stg',
      'failing supp-stg',
      'ready shop-prod',
    ])
  })
  it('says what breaks, since when and how much of it, in a sentence', () => {
    const w = world()
    const [courier] = needsOfAll(projectsOf(w), [], (id) => read(w, id))
    expect([courier.title, courier.since, courier.detail]).toEqual([
      'tracker keeps running out of memory',
      at(0, 14, 10),
      'It began 16 minutes after #57 went live. 1 request in 12 fails.',
    ])
  })
  it('does not guess: without the workers’ events it only restarts', () => {
    const w = world()
    expect(troubleOf(envOf(w, 'cour-prod'))).toBe('tracker keeps restarting')
    expect(troubleDetail(envOf(w, 'cour-prod'), {}, null)).not.toContain('It began')
  })
  it('counts the well ones, and never those it could not read', () => {
    const w = world()
    const say = () =>
      headline(
        needsOfAll(projectsOf(w), [], (id) => read(w, id)),
        projectsOf(w),
      )
    expect(say()).toEqual({ title: '2 need you', detail: 'One is failing, one waits. Five are well.' })
    w.projects[3].envs[0].health = null
    expect(say().detail).toBe('One is failing, one waits. Four are well. One can’t be read.')
  })
  it('is calm when all is well, and says so only of what is live', () => {
    const w = world()
    w.projects = [w.projects[3]]
    expect(headline(needsOfAll(projectsOf(w), []), projectsOf(w))).toEqual({
      title: 'Nothing needs you',
      detail: 'Everything that is live answers.',
    })
    w.deployments['docs-prod'] = []
    expect(headline([], projectsOf(w)).detail).toBe('Nothing is live yet.')
  })
})

describe('the way back', () => {
  const list = (w: World, env: string) => read(w, env).deployments
  it('is the version that served before, with how long it did', () => {
    const back = wayBack(list(world(), 'cour-prod'))
    expect([back?.serving.number, back?.target.number, lasting(back?.served ?? 0)]).toEqual([57, 56, '20 hours'])
  })
  it('skips one that never went live', () => {
    const w = world()
    w.deployments['shop-prod'] = w.deployments['shop-prod'].filter((d) => d.number !== 214)
    expect(wayBack(list(w, 'shop-prod'))?.target.number).toBe(208)
  })
  it('is none while another version is on its way or waits, nor for a first one', () => {
    const w = world()
    expect(wayBack(list(w, 'shop-prod'))).toBeNull()
    expect(wayBack(list(w, 'supp-prod'))).toBeNull()
    expect(wayBack(list(w, 'docs-prod'))).toBeNull()
  })
  it('holds only while what was on the screen still does', () => {
    const w = world()
    const seen = wayBack(list(w, 'cour-prod'))
    if (!seen) throw new Error('no way back')
    expect(movedOn(seen, list(w, 'cour-prod'))).toBeNull()
    const next = (more: Partial<Deployment>): Deployment => ({ ...seen.serving, id: 'dep-58', number: 58, ...more })
    const all = [seen.serving, seen.target]
    expect(movedOn(seen, [next({ current: false, status: 'in_progress' }), ...all])).toBe('#58 is on its way')
    expect(movedOn(seen, [next({ current: true }), { ...seen.serving, current: false }, seen.target])).toBe(
      '#58 serves now, not #57',
    )
    expect(movedOn(seen, [seen.serving])).toBe('#56 can’t come back any more')
  })
})

describe('from staging to production', () => {
  it('counts what production lacks, also while another version goes up', () => {
    const w = world()
    const shop = projectOf(w, 'shop')
    const ahead = aheadOf(shop)
    expect([ahead?.from.name, ahead?.to.name]).toEqual(['staging', 'production'])
    expect(crossing(commitsOf(w, 'shop-stg'), null, 'b27e0d4', '51ad9c0').waiting).toHaveLength(5)
    // #214 is on its way there: that is the news.
    expect(readyOf(shop)).toBeNull()
  })
  it('does not offer a version older than what production runs', () => {
    expect(aheadOf(projectOf(world(), 'courier'))).toBeNull()
    expect(aheadOf(projectOf(world(), 'support'))).toBeNull()
  })
  it('places a commit in each environment', () => {
    const w = world()
    const commits = commitsOf(w, 'shop-stg')
    const row = (i: number) => inOrder(projectOf(w, 'shop').envs).map((e) => placeOf(commits, i, e))
    expect(row(0)).toEqual(['missing', 'serves', 'missing'])
    expect(row(1)).toEqual(['coming', 'has', 'missing'])
    expect(row(5)).toEqual(['serves', 'has', 'has'])
  })
  it('finds what production runs that staging never got', () => {
    const w = world()
    expect(skipped(commitsOf(w, 'cour-prod'), projectOf(w, 'courier')).map((e) => e.name)).toEqual(['staging'])
    expect(skipped(commitsOf(w, 'supp-prod'), projectOf(w, 'support'))).toEqual([])
    expect(skipped([], projectOf(w, 'courier'))).toEqual([])
  })
})

describe('a moment', () => {
  const w = world()
  const { bars, vitals, deployments } = read(w, 'cour-prod')
  const usage = readUsage(get(w, '/environments/cour-prod/machines/usage'))
  const groups = readGroups(get(w, '/environments/cour-prod/machines'))
  it('is what was true then', () => {
    const m = momentAt(at(0, 14, 10), bars, deployments, usage, groups)
    expect([m.from, m.to, m.serving?.number, lasting(m.served ?? 0)]).toEqual([
      at(0, 14),
      at(0, 14, 15),
      57,
      '16 minutes',
    ])
    expect(m.errors).toBeGreaterThan(50)
    expect([m.memory?.group, m.memory?.full]).toEqual(['tracker', true])
    expect(momentAt(at(0, 13), bars, deployments, usage, groups).serving?.number).toBe(56)
  })
  it('leaves out what it does not know', () => {
    expect(momentAt(at(0, 14, 10), { ...bars, asOf: null }, null, null, null)).toMatchObject({
      requests: null,
      errors: null,
      memory: null,
      serving: null,
      served: null,
    })
    // Older than every version that was read: none is named.
    expect(servedAt(deployments, at(-60))).toBeNull()
  })
  it('shows the group that is fullest', () => {
    if (!usage) throw new Error('no usage')
    expect(fullest(groups, usage, at(0, 14), at(0, 15)).map((g) => g.group.name)).toEqual(['live', 'app'])
  })
  it('steps from one thing that happened to the next', () => {
    const all = happenedIn(deployments, vitals, at(0, 12), at(0, 15, 15))
    expect(around(all, at(0, 14, 10))).toEqual({
      before: { at: at(0, 13, 51) + 176_000, text: '#57 went live' },
      after: { at: at(0, 14, 21), text: 'tracker restarted' },
    })
  })
  it('folds lines that say the same, problems first', () => {
    const lines = readLines(
      get(w, '/environments/cour-prod/logs', {
        since: new Date(at(0, 14)).toISOString(),
        until: new Date(NOW).toISOString(),
      }),
    )
    const folded = foldLines(lines, 3)
    expect(folded.map((l) => [l.level, l.count])).toEqual([
      ['error', 1],
      ['error', 2],
      ['warn', 1],
    ])
  })
})

describe('everybody’s day', () => {
  it('tells what goes on first, then the bad hours', () => {
    const w = world()
    const all = projectsOf(w)
      .flatMap((p) => p.envs)
      .map((env) => ({ env, bars: read(w, env.id).bars, began: env.id === 'cour-prod' ? at(0, 14, 10) : null }))
    expect(stories(all).map((s) => [s.text, s.at])).toEqual([
      ['courier fails since', at(0, 14, 10)],
      ['shop had a bad hour at', at(0, 10, 45)],
    ])
  })
  it('draws who has more requests taller, and nobody too small to see', () => {
    expect(heightOf(183_000, 183_000)).toBe(72)
    // A staging with a fortieth of the requests is a low lane, not almost as tall.
    expect(heightOf(4300, 183_000)).toBeLessThan(35)
    expect(heightOf(4300, 183_000)).toBeGreaterThan(heightOf(40, 183_000))
    expect(heightOf(0, 183_000)).toBe(24)
  })
  it('says whether anybody else failed at that moment', () => {
    expect(thenSaid(day(FINE, BAD), [day(FINE, FINE)], null)).toBe('50 of 500 failed. Nobody else failed.')
    expect(thenSaid(day(FINE, BAD), [day(FINE, BAD)], null)).toBe('50 of 500 failed. 1 more failed then.')
    expect(thenSaid(day([0, 0]), [], null)).toBe('Nothing was counted here.')
  })
  it('ends every lane together', () => {
    const { bars } = read(world(), 'shop-prod')
    expect(lastHours(bars, 6)).toMatchObject({ from: DAY_FROM + 18 * HOUR })
    expect(lastHours(bars, 6).requests).toHaveLength(24)
  })
})

describe('words', () => {
  it('says how long, and one in how many', () => {
    expect([40_000, 62 * MINUTE, 20 * HOUR, 72 * HOUR].map(lasting)).toEqual([
      '40 seconds',
      '1 h 2 min',
      '20 hours',
      '3 days',
    ])
    expect([shareText(9, 100), shareText(100, 100), shareText(90, 100)]).toEqual([
      '1 request in 11 fails',
      'Every request fails',
      '90 of 100 requests fail',
    ])
  })
  it('names the one value a version waits for', () => {
    const [held] = read(world(), 'supp-prod').deployments
    expect(needsOf(held)).toBe('needs a value for CHAT_WEBHOOK_SECRET')
  })
  it('never says a word about what is paid', () => {
    const refusals = [
      { code: 'TRIAL_ENDED', message: 'no' },
      { code: 'PAYMENT_REQUIRED', message: 'no' },
      { code: 'X', message: 'no', status: 402 },
      // One word of it in a sentence is enough.
      ...['trial', 'upgrade', 'invoice', '$'].map((word) => ({ code: 'X', message: `See ${word} first` })),
    ]
    for (const r of refusals) expect(why(r)).toBe('Ask an owner of the team')
    expect(speaksOfMoney('The plan of this deploy has two problems')).toBe(false)
  })
  it('says a refusal without its code', () => {
    expect(why({ code: 'FORBIDDEN', message: 'nope' })).toBe('Your role in the team doesn’t allow it')
    expect(why({ code: 'X', message: 'The branch is gone.' })).toBe('The branch is gone')
    expect(why({ code: 'X', message: 'boom', status: 503 })).toBe('iii cloud has a problem of its own')
  })
})

describe('a reading that says the same', () => {
  it('is the same object, and only what changed is new', () => {
    const w = world()
    const old = projectsOf(w)
    expect(reuse(old, projectsOf(w))).toBe(old)
    w.projects[2].envs[1].health = 'down'
    const next = reuse(old, projectsOf(w))
    expect(next).not.toBe(old)
    expect(next.map((p, i) => p === old[i])).toEqual([true, true, false, true])
    expect(next[2].envs.map((e, i) => e === old[2].envs[i])).toEqual([true, false, true])
    // A newer one on top moves nobody.
    const list = readDeployments(get(w, '/environments/cour-prod/deployments'))
    const more = reuse(list, [{ ...structuredClone(list[0]), id: 'dep-58' }, ...structuredClone(list)])
    expect(more.slice(1).every((d, i) => d === list[i])).toBe(true)
    expect(reuse([1, 2], [1])).toEqual([1])
    expect(reuse({ a: undefined }, { b: undefined })).toEqual({ b: undefined })
  })
})

describe('an answer that is not what was expected', () => {
  it('costs the entry and not the screen', () => {
    const w = world()
    const raw = get(w, '/projects/summary') as { projects: Json[] }
    raw.projects.push({ id: 7 }, null as never, { id: 'new', name: 'new', environments: [null, { id: 'x' }] })
    const names = readSummary(raw, TEAM)?.projects.map((p) => p.name)
    expect(names).toContain('shop')
    expect(names).toHaveLength(5)
    expect(readSummary('no', TEAM)).toBeNull()
    expect(readTraffic({ buckets: 'no' })).toBeNull()
    expect(readDeployments({ deployments: [{}, deployment(ONE)] })).toHaveLength(1)
  })
  it('reads who is signed in, and that an API key is not a person', () => {
    expect(readLook(status())).toMatchObject({ sign: 'in', key: false, who: 'Ana' })
    const byKey = status({ connection: { ...(status().connection as Json), method: 'api_key' } })
    expect(readLook(byKey)).toMatchObject({ key: true })
  })
})
const ONE = { n: 1, env: 'x', asked: NOW, by: 'Ana', sha: 'abc', message: 'One' }

describe('what is drawn as boxes', () => {
  it('is a picture a host can read, as wide as it is drawn', () => {
    const src = picture(4, 6, [{ x: 0, y: 0, w: 4, h: 6, edge: 1 }], '#808080')
    const bytes = Buffer.from(src.replace('data:image/png;base64,', ''), 'base64')
    expect(bytes.subarray(1, 4).toString()).toBe('PNG')
    expect([bytes.readUInt32BE(16), bytes.readUInt32BE(20)]).toEqual([12, 18])
    // Decoded: an edge of one dp, and nothing inside it.
    const at = bytes.indexOf('IDAT')
    const raw = inflateSync(bytes.subarray(at + 4, at + 4 + bytes.readUInt32BE(at - 4)))
    const row = (y: number) => {
      const line = raw.subarray(y * 3 + 1, y * 3 + 3)
      return [...line]
        .map((b) => b.toString(2).padStart(8, '0'))
        .join('')
        .slice(0, 12)
    }
    expect([row(0), row(8)]).toEqual(['111111111111', '111000000111'])
  })
  it('fills one on its way from the ground, as far as it came', () => {
    const [dot, body, full] = edgeOf(BOX.large, 0.5)
    expect([dot.edge, body.edge, full.edge]).toEqual([1, 1, undefined])
    expect(full.y + full.h).toBe(body.y + body.h)
    expect(full.h / body.h).toBeCloseTo(0.5, 1)
    expect(edgeOf(BOX.large, 0)).toHaveLength(2)
    expect(edgeOf(BOX.large, 7)[2].h).toBe(body.h)
  })
})

describe('the readings a restart ended', () => {
  const span = [0, 5 * MINUTE] as const
  it('are the full ones, not the low one of the worker that began again', () => {
    // 4 is the end of a life, 5 has the first minutes of the next.
    expect([...killedAt([4, 5, 6, 8, 9, 2, 4], [27 * MINUTE], ...span)]).toEqual([4])
    // It died late in a stretch: that stretch is the full one.
    expect([...killedAt([4, 5, 6, 8, 9, 2, 4], [24 * MINUTE], ...span)]).toEqual([4])
  })
  it('say nothing where nothing was read, or nothing restarted', () => {
    expect(killedAt([null, null, null], [7 * MINUTE], ...span).size).toBe(0)
    expect(killedAt([4, 5], [], ...span).size).toBe(0)
    expect(killedAt([], [MINUTE], ...span).size).toBe(0)
  })
})

describe('what a version waits for', () => {
  it('is each secret once, and only secrets', () => {
    const d = readDeployment({
      id: 'd',
      number: 1,
      status: 'needs_action',
      created_at: '2026-12-18T00:00:00Z',
      plan_issues: ['A', 'A', 'B']
        .map((n) => ({
          code: 'SECRET_MISSING',
          severity: 'block',
          location: { path: `containers.x.environment.${n}` },
        }))
        .concat([{ code: 'RESOURCE_CONFIRM', severity: 'block', location: { path: 'x' } }]),
    })
    expect(missingOf(d as Deployment)).toEqual(['A', 'B'])
  })
})

describe('a reason that sends a person elsewhere', () => {
  it('loses that sentence', () => {
    expect(why({ code: 'X', message: 'The plan has blocks. Open https://cloud.example/x to answer.' })).toBe(
      'The plan has blocks',
    )
    expect(why({ code: 'X', message: 'Do it in the console.' })).toBe('iii cloud gave no reason')
  })
})
