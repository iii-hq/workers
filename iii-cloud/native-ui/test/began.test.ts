/** What fails, and what came at about that time: which of them was first is said where the numbers prove it, and nowhere else. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import type { Bars } from '../src/model/api'
import { mayBefore } from '../src/model/day'
import { app, FOLD, PHONE, read, type Worker, worker } from './fake'
import { mended, watching, withHands } from './hands'
import { giveInside, inside } from './inside'
import { DAY_FROM, HOUR, iso, type Json, MINUTE, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host ?? {}
  host?.dispose()
  if (host) expect([exceptions, violations]).toEqual([[], []])
})
const QUARTER = 15 * MINUTE
const BAR = DAY_FROM + 90 * QUARTER
const BACK = 'back:cour-prod'
const AGO = 'between 1 h 12 min and 1 h 27 min ago'
const one = (w: Worker, n: number) => w.cloud.deployments['cour-prod'].find((d) => d.number === n) as Json
/** #56 and #57 of courier production went live at these times; so many of each bar's requests, and of them so many failed. */
const made = (at: [v56: number, v57: number], day: (i: number) => { requests: number; errors: number }) => {
  const w = worker(world({ deaths: [] }))
  one(w, 56).finished_at = iso(at[0])
  one(w, 57).finished_at = iso(at[1])
  w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q, i) => ({ ...q, ...day(i) }))
  // Nothing restarts: only the requests say that it fails.
  w.cloud.projects[0].envs[0].looping = []
  w.cloud.projects[0].envs[0].health = 'healthy'
  return w
}
/** Of 600 in a quarter of an hour all fail from `broke` minutes into the bar on. */
const all = (broke: number) => (i: number) => ({
  requests: 600,
  errors: i > 90 ? 600 : i === 90 ? 40 * (15 - broke) : 0,
})
const act = (at: number, type: string, summary: string): Json => ({
  id: 'act-ana',
  at: iso(at),
  actor: { type: 'user', id: 'user-ana', name: 'Ana' },
  type,
  environment_id: 'cour-prod',
  summary,
})
/** What each page says of it. */
const says = async (w: Worker) => {
  host = await app(giveInside(w, inside()), { env: PHONE })
  await host.mount('env', { id: 'cour-prod' })
  await host.tick(1000)
  const env = {
    card: read(host, 'change')[0],
    serving: read(host, 'f-serving'),
    button: [host.prop(BACK, 'text'), host.prop(BACK, 'kind')],
    line: read(host, 'back-line')[0],
  }
  await host.mount('back', { env: 'cour-prod' })
  await host.tick(1000)
  const back = [host.prop('hold-back', 'text'), host.prop('hold-back', 'kind'), read(host, 'then')[0]]
  await host.mount('needs', {})
  await host.tick(600)
  const needs = read(host, 'failing:cour-prod').join(' ')
  await host.mount('activity', { project: 'courier' })
  await host.tick(600)
  return { ...env, back, needs, title: read(host, 'activity-title')[0], text: read(host).join(' ') }
}
const MAY = 'It may have failed before #57 came.'
const NEVER = /about when|the time of|about the time/i

describe('a failing that was there before the version that came to mend it', () => {
  it('A: from minute 1 of the bar on, #57 at minute 13: the way back is no bright one, and why is said', async () => {
    const live = BAR + 13 * MINUTE
    const it = await says(made([live - 3 * HOUR, live], all(1)))
    expect(it.button).toEqual(['Go back to a version', 'outline'])
    // None of its own bars failed, which alone would speak for it.
    expect(it.line).toBe(`#56 served for 3 hours before it. ${MAY}`)
    expect(it.back).toEqual([
      'Hold to go back to #56',
      'outline',
      expect.stringMatching(/^It may have failed before #57 came\. /),
    ])
    expect(it.needs).toContain('It began in the same 15 minutes in which #57 went live.')
    expect(it.title).toBe(`It began ${AGO}`)
    expect(it.text).not.toMatch(NEVER)
    // How long it had served by then is nothing.
    expect(it.serving).toEqual(['#57', 'serving'])
  })
  it('B: the same by the hour, #57 at minute 52 of it', async () => {
    const hour = DAY_FROM + 22 * HOUR
    const w = made([hour - 5 * HOUR, hour + 52 * MINUTE], (i) => ({ requests: 600, errors: i >= 88 ? 590 : 0 }))
    w.cloud.refused['/cour-prod/traffic'] = { status: 503, code: 'DOWN', message: 'x' }
    const it = await says(w)
    expect([it.button, it.line]).toEqual([
      ['Go back to a version', 'outline'],
      `#56 served for 5 h 52 min before it. ${MAY}`,
    ])
    expect(it.needs).toContain('It began in the same hour in which #57 went live.')
  })
  it('C: two in the bar, #56 at minute 2 and #57 at minute 11: both are named, and neither is a bright way back', async () => {
    const it = await says(made([BAR + 2 * MINUTE, BAR + 11 * MINUTE], all(2)))
    expect(it.button).toEqual(['Go back to a version', 'outline'])
    expect(it.line).toBe(`#56 served for 9 minutes before it. ${MAY}`)
    expect(it.back[1]).toBe('outline')
    expect(it.needs).toContain('It began in the same 15 minutes in which #56 and #57 went live.')
    expect(it.title).toBe(`It began ${AGO}`)
  })
  it.each([
    3, 20,
  ])('K: some of ten requests fail for hours, and some more since #57: %d hours of #56', async (hours) => {
    const live = BAR + 13 * MINUTE
    const w = made([live - hours * HOUR, live], (i) => ({ requests: 10, errors: i >= 90 ? 6 : i >= 70 ? 4 : 0 }))
    const it = await says(w)
    expect(it.button).toEqual(['Go back to a version', 'outline'])
    expect(it.line).toContain(MAY)
  })
  // No request goes to it: its restarts alone say that it fails, each to the second.
  it.each([
    ['from 40 minutes before #57', -40, ['Go back to a version', 'outline'], true],
    ['from when #57 was on its way', -1, ['Back to #56', 'primary'], false],
    ['from 2 minutes after #57', 2, ['Back to #56', 'primary'], false],
  ])('a worker that restarts %s', async (_, first, button, may) => {
    const live = NOW - 100 * MINUTE
    const deaths = [0, 10, 21, 33, 47, 60, 75].map((m) => live + (first + m) * MINUTE)
    const w = worker(world({ deaths }))
    one(w, 56).finished_at = iso(live - 5 * HOUR)
    Object.assign(one(w, 57), { created_at: iso(live - 4 * MINUTE), started_at: iso(live - 4 * MINUTE) })
    one(w, 57).finished_at = iso(live)
    w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q) => ({ ...q, requests: 600, errors: 0 }))
    host = await app(giveInside(w, inside()), { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    expect([host.prop(BACK, 'text'), host.prop(BACK, 'kind')]).toEqual(button)
    expect(read(host, 'back-line')[0].includes(MAY)).toBe(may)
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(1000)
    expect([host.prop('hold-back', 'kind'), read(host, 'then')[0].includes(MAY)]).toEqual([button[1], may])
  })
  it('I: the page has no bright hold for one of which requests failed, nor for one nobody counted', async () => {
    const [from, to] = [BAR - 10 * HOUR, BAR - 2 * HOUR]
    const day = (errors: number) => (i: number) => ({ requests: 600, errors: i > 60 && i < 80 ? errors : 0 })
    const kind = async (w: Worker) => {
      host = await app(w, { env: PHONE })
      await host.mount('back', { env: 'cour-prod' })
      await host.tick(1000)
      const is = [host.prop('hold-back', 'text'), host.prop('hold-back', 'kind')]
      host.dispose()
      return is
    }
    expect(await kind(made([from, to], day(60)))).toEqual(['Hold to go back to #56', 'outline'])
    expect(await kind(made([from, to], day(0)))).toEqual(['Hold to go back to #56', 'primary'])
    // It was over before the first bar of the week.
    expect(await kind(made([NOW - 240 * HOUR, NOW - 200 * HOUR], day(0)))).toEqual([
      'Hold to go back to #56',
      'outline',
    ])
  })
  it('and one that only fails since it came is the brightest way back, on both pages', async () => {
    for (const into of [0, 1, 7, 13]) {
      const live = BAR + into * MINUTE
      const it = await says(made([live - 3 * HOUR, live], all(into)))
      expect([into, it.button, it.back.slice(0, 2)]).toEqual([
        into,
        ['Back to #56', 'primary'],
        ['Hold to go back to #56', 'primary'],
      ])
      expect(it.text + it.line).not.toMatch(/already failed|may have/)
      host.dispose()
    }
  })
})

describe('a version that was well to its end, and the next one breaks it', () => {
  /** `fails`: what part fails so many minutes after #57 went live; `deaths`: when a worker restarted, by the same clock. */
  const broken = (into: number, fails: (m: number) => number, { served = 3, deaths = [] as number[] } = {}) => {
    const live = BAR + into * MINUTE
    const w = worker(world({ deaths: deaths.map((m) => live + m * MINUTE) }))
    one(w, 56).finished_at = iso(live - served * HOUR)
    Object.assign(one(w, 57), { created_at: iso(live - 4 * MINUTE), started_at: iso(live - 4 * MINUTE) })
    one(w, 57).finished_at = iso(live)
    w.cloud.deployments['cour-prod'] = w.cloud.deployments['cour-prod'].filter(
      (d) => Number(d.number) >= 56 || Date.parse(String(d.finished_at)) < live - (served + 1) * HOUR,
    )
    w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q, i) => {
      const since = Array.from({ length: 15 }, (_, m) => (DAY_FROM + i * QUARTER - live) / MINUTE + m)
      const errors = since.reduce((a, m) => a + (m < 0 ? 0 : 40 * fails(m)), 0)
      return { ...q, requests: 600, errors: Math.round(errors) }
    })
    if (!deaths.length) Object.assign(w.cloud.projects[0].envs[0], { looping: [], health: 'healthy' })
    return w
  }
  const at = async (w: Worker) => {
    host = await app(giveInside(w, inside()), { env: PHONE })
    await host.mount('env', { id: 'cour-prod' })
    await host.tick(1000)
    const env = [host.prop(BACK, 'text'), host.prop(BACK, 'kind'), read(host, 'back-line')[0]]
    await host.mount('back', { env: 'cour-prod' })
    await host.tick(1000)
    return { env, back: [host.prop('hold-back', 'kind'), read(host, 'then')[0]], side: read(host, 'side:56').slice(-2) }
  }
  const DIES = [1, 13, 25, 37, 49, 61, 73]
  it.each<[string, () => Worker]>([
    ['L: all fail for 6 minutes, and then 3 of 10', () => broken(3, (m) => (m < 6 ? 1 : 0.3))],
    [
      'M: a worker dies after a minute, and each 12 minutes again',
      () => broken(8, (m) => (DIES.some((d) => m >= d && m < d + 2) ? 1 : 0), { deaths: DIES }),
    ],
    [
      'Q: all fail; one worker had restarted 2 minutes before #57 was sent',
      () => broken(9, () => 1, { deaths: [-6, ...DIES] }),
    ],
    [
      'R: no request fails, and workers die; one had restarted 50 minutes before',
      () => broken(9, () => 0, { deaths: [-50, ...DIES] }),
    ],
  ])('is never said to have failed: that is in doubt. %s', async (_, make) => {
    const { env, back } = await at(make())
    expect(env).toEqual(['Go back to a version', 'outline', `#56 served for 3 hours before it. ${MAY}`])
    expect(back).toEqual(['outline', expect.stringMatching(/^It may have failed before #57 came\. /)])
  })
  // The day's bars don't have its start, and all that they have of it was well.
  it.each([
    // The page has the week as well, and a longer part in it.
    ['N', 30, '30 hours', '4 of 67,200 failed in 28 hours'],
    ['O', 9 * 24, '9 days', '54,000 requests in 22 hours, none failed'],
  ])('%s: is the brightest way back after %d hours too, by the part of it that was counted', async (_, served, long, said) => {
    const { env, back, side } = await at(broken(3, () => 1, { served }))
    expect(env).toEqual([
      'Back to #56',
      'primary',
      `Press and hold. #56 served for ${long} before it, and none of 54,000 requests failed in the 22 hours that can be told apart.`,
    ])
    expect([back[0], side]).toEqual(['primary', [`Served ${long}`, said]])
  })
  // #57 is well for most of a day, so little of the time of #56 is among the day's bars; how it was before is not.
  it.each([
    [45, 'outline', ''],
    [5 * 60 + 45, 'outline', ''],
    [6 * 60, 'primary', ', and none of 14,400 requests failed in the 6 hours that can be told apart'],
  ])('and not by so little of it that it says nothing of days: %d minutes', async (part, kind, told) => {
    for (const [served, long] of [
      [72, '3 days'],
      [216, '9 days'],
    ] as const) {
      const into = part - 90 * 15
      const { env } = await at(broken(into, (m) => (m > 60 - into ? 1 : 0), { served }))
      expect([served, ...env]).toEqual([
        served,
        'Back to #56',
        kind,
        `Press and hold. #56 served for ${long} before it${told}.`,
      ])
      host.dispose()
    }
  })
  it('though a part as small that failed does speak against it', async () => {
    const w = broken(45 - 90 * 15, (m) => (m > 1300 ? 1 : 0), { served: 72 })
    w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q, i) => (i < 3 ? { ...q, errors: 60 } : q))
    const { env } = await at(w)
    expect(env).toEqual([
      'Go back to a version',
      'outline',
      '#56 served for 3 days before it, and 180 of 1,800 requests failed in the 45 minutes that can be told apart.',
    ])
  })
  it('and not where some of that part failed, or it may have', async () => {
    const w = broken(3, () => 1, { served: 30 })
    w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q, i) => (i > 20 && i < 50 ? { ...q, errors: 60 } : q))
    const { env, back } = await at(w)
    expect([...env.slice(0, 2), back[0]]).toEqual(['Go back to a version', 'outline', 'outline'])
    expect(env[2]).toBe(
      '#56 served for 30 hours before it, and 1,740 of 54,000 requests failed in the 22 hours that can be told apart.',
    )
    host.dispose()
    const doubt = await at(broken(13, (m) => (m < 6 ? 1 : 0.1), { served: 30 }))
    expect(doubt.env).toEqual(['Go back to a version', 'outline', `#56 served for 30 hours before it. ${MAY}`])
  })
})

describe('the record of what broke', () => {
  it('D: is not said to have failed from the time of the version that mended it', async () => {
    const w = worker(mended())
    const bar = DAY_FROM + 80 * QUARTER
    one(w, 58).finished_at = iso(bar + 2 * MINUTE)
    const back = { ...one(w, 58), id: 'dep-cour-59', number: 59, type: 'rollback', finished_at: iso(bar + 11 * MINUTE) }
    one(w, 58).current = false
    w.cloud.deployments['cour-prod'].unshift({ ...back, current: true })
    w.cloud.days['cour-prod'] = w.cloud.days['cour-prod'].map((q, i) => ({
      ...q,
      requests: 600,
      errors: i === 80 ? 360 : 0,
    }))
    host = await app(giveInside(w, inside()), { env: PHONE })
    await host.mount('activity', { project: 'courier' })
    await host.tick(1000)
    expect(read(host, 'activity-title')).toEqual(['It failed for 15 minutes, and works again'])
    const text = read(host).join(' ')
    expect(text).toContain('Within 15 minutes from then')
    expect(text).not.toMatch(/\bfrom (about|right|\d)|the time of|after (Leo|Mira|Ana)?’?s? ?#5[89]/)
  })
  it.each([
    ['a restart', 'group.restart', 'Restarted group tracker of production.'],
    ['a start', 'environment.start', 'Starting production.'],
    ['a stop', 'environment.stop', 'Stopping production.'],
    ['a setting', 'config.apply', 'Applied config version 10.'],
  ])('E: names what was changed before it, and not %s of the same minutes', async (_, type, summary) => {
    const w = made([BAR - 20 * HOUR, BAR - 3 * HOUR], all(1))
    w.cloud.activity.unshift(act(BAR + 13 * MINUTE, type, summary))
    const it = await says(w)
    expect(it.title).toBe('It began 3 hours after Leo’s #57')
    expect([it.card, it.button]).toEqual(['#57 went live 3 hours before it began', ['Back to #56', 'primary']])
  })
})

it.each([5, 14, 40, 59, 61])('H: an agent’s page says that #57 went live %d minutes after it began', async (late) => {
  const w = withHands(worker(mended()), () => [watching()])
  const live = Date.parse(String(one(w, 57).finished_at))
  const was = w.more['iii-cloud::handoff::brief'] as (p: unknown) => Json
  w.more['iii-cloud::handoff::brief'] = (p) => {
    const b = was(p)
    const moment = { ...(b.moment as Json), from: iso(live - late * MINUTE), deployment_id: one(w, 57).id }
    return { ...b, moment }
  }
  host = await app(w, { env: FOLD })
  await host.mount('agent', { id: String(watching().id) })
  await host.tick(1000)
  const long = late > 60 ? '1 h 1 min' : `${late} minutes`
  expect(read(host, 'got').filter((x) => /began|went live/.test(x))).toEqual([`#57 went live ${long} after that.`])
})

it('and nothing of when it went live where it never did', async () => {
  const w = withHands(worker(mended()), () => [watching()])
  const live = Date.parse(String(one(w, 57).finished_at))
  Object.assign(one(w, 57), { status: 'failed', current: false })
  const was = w.more['iii-cloud::handoff::brief'] as (p: unknown) => Json
  w.more['iii-cloud::handoff::brief'] = (p) => {
    const b = was(p)
    const moment = { ...(b.moment as Json), from: iso(live - 5 * MINUTE), deployment_id: one(w, 57).id }
    return { ...b, moment }
  }
  host = await app(w, { env: FOLD })
  await host.mount('agent', { id: String(watching().id) })
  await host.tick(1000)
  expect(read(host, 'got').join(' ')).not.toContain('#57 went live')
})

describe('whether it may have failed before', () => {
  const LIVE = NOW - 90 * MINUTE
  /** Six hours of bars; a version came at `into` of the 20th, and of what came from `broke` on `rate` fails. */
  const bars = (broke: number, rate: number, each = 600, until = 24): Bars => {
    const from = LIVE - 20 * QUARTER
    const errors = Array.from({ length: until }, (_, i) => {
      const part = Math.min(1, Math.max(0, (from + (i + 1) * QUARTER - (LIVE + broke * MINUTE)) / QUARTER))
      return Math.round(each * part * rate)
    })
    return {
      from,
      every: QUARTER,
      requests: errors.map(() => each),
      errors,
      asOf: NOW,
      timed: null,
      quick: null,
    } as Bars
  }
  const before = LIVE - 3 * HOUR
  it('is seen from five minutes on, whatever part fails, and is never held against one that began it', () => {
    for (const rate of [1, 0.3, 0.1])
      for (let into = 0; into < 15; into++) {
        expect(mayBefore(bars(into, rate), LIVE + into * MINUTE, before), `${rate} ${into}`).toBe(false)
        for (let broke = -40; broke <= into - 5; broke++)
          expect(mayBefore(bars(broke, rate), LIVE + into * MINUTE, before), `${rate} ${broke} ${into}`).toBe(true)
      }
  })
  it('is in doubt while no later bar says how much of it fails, of too few requests, and of two in one bar', () => {
    const live = LIVE + 9 * MINUTE
    expect(mayBefore(bars(9, 1, 600, 21), live, before)).toBe(true)
    expect(mayBefore(bars(9, 1, 6, 22), live, before)).toBe(true)
    // Four came in its own bar, of the hundreds of the next ones.
    const quiet = bars(9, 1)
    const at = (all: readonly number[], n: number) => all.map((x, i) => (i === 20 ? n : x))
    expect(mayBefore({ ...quiet, requests: at(quiet.requests, 4), errors: at(quiet.errors, 2) }, live, before)).toBe(
      true,
    )
    expect(mayBefore(bars(9, 1), live, LIVE + 2 * MINUTE)).toBe(true)
  })
  it('is no question where nothing fails, nor of what began a bar later', () => {
    expect(mayBefore(bars(0, 0), LIVE, before)).toBe(false)
    expect(mayBefore(bars(20, 1), LIVE + 9 * MINUTE, before)).toBe(false)
  })
})
