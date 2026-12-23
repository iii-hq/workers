// Overview's Timeline and Logs' Explore: the second view of data the page already reads, in the address (`view`).
// The pure rules (masking, grouping, NEW SINCE, the sample note, the tracks and their order, what a change did) and
// the two pages on the boards.
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { apiPath, base, T, TEAM } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { boards as logBoards } from '../fixtures/logs'
import { boards } from '../fixtures/overview'
import type { LogLine } from '../follow'
import { newSince, patternOf, patternsOf, sampleNote } from '../patterns'
import { pathOf, routeFromContext } from '../route'
import { changesOf, errorsCompared, HOUR, marksOf, place, TRACKS, trackOf } from '../timelineData'
import type { EnvTraffic } from '../types'
import { board, btn, click, cloudAnswers, ctx, el, flush, mount, usePage } from './util'

usePage()
beforeAll(() => void vi.stubEnv('TZ', 'America/Sao_Paulo'))
afterAll(() => void vi.unstubAllEnvs())
afterEach(() => vi.useRealTimers())

const line = (message: string, extra: Partial<LogLine> = {}): LogLine => ({
  time: '2026-11-27T10:00:00Z',
  source: 'worker',
  group: 'app',
  worker: 'http',
  level: 'error',
  message,
  ...extra,
})

describe('patterns', () => {
  it('masks what changes from one line to the next: numbers, ids, hashes, durations and quoted text', () => {
    expect(patternOf('timeout after 5s for 7f3a9c1e22b0')).toBe('timeout after <duration> for <hex>')
    expect(patternOf('timeout after 12.5ms for 91bc04d2aa11')).toBe('timeout after <duration> for <hex>')
    expect(patternOf('user 3f2b8c1a-0d4e-4f6a-9b1c-2d3e4f5a6b7c not found')).toBe('user <id> not found')
    expect(patternOf('GET /v1/items/42 took 2.41 s')).toBe('GET /v1/items/<n> took <n> s')
    expect(patternOf('open "/tmp/a b" failed')).toBe('open "…" failed')
    expect(patternOf("can't connect to 10.0.0.1")).toBe("can't connect to <n>")
    // a JSON line is its message, a tracing logger's line is without its prefix
    expect(patternOf('{"fields":{"message":"retry 3 of 5"}}')).toBe('retry <n> of <n>')
    expect(patternOf('2026-11-27T10:56:51.643576Z ERROR iii::x: boom 7')).toBe('boom <n>')
  })

  it('groups lines by pattern, level and worker: the most severe first, then the most lines', () => {
    const lines = [
      line('slow 1', { level: 'warn' }),
      line('slow 2', { level: 'warn', worker: 'db', time: '2026-11-27T10:05:00Z' }),
      line('slow 3', { level: 'warn' }),
      line('boom 1'),
      line('slow 4', { level: 'warn', time: '2026-11-27T09:00:00Z' }),
    ]
    const ps = patternsOf(lines)
    expect(ps.map((p) => [p.template, p.head.level, p.head.worker, p.lines.length])).toEqual([
      ['boom <n>', 'error', 'http', 1],
      ['slow <n>', 'warn', 'http', 3],
      ['slow <n>', 'warn', 'db', 1],
    ])
    expect(ps[1].first).toBe('2026-11-27T09:00:00Z')
    expect(ps[1].last).toBe('2026-11-27T10:00:00Z')
    expect(ps[1].workers).toEqual(['http'])
  })

  it('is new since a deployment when none of the lines before it has the pattern', () => {
    const ps = patternsOf([line('boom 1'), line('slow 1', { level: 'warn' })])
    const fresh = newSince(ps, [line('boom 9')])
    expect(fresh && [...fresh]).toEqual([ps.find((p) => p.template === 'slow <n>')?.key])
    // the same words from another worker are a pattern of their own
    expect(newSince(ps, [line('boom 9', { worker: 'db' })])?.size).toBe(2)
    // nothing before it: everything is new; nothing read: nothing is said
    expect(newSince(ps, [])?.size).toBe(2)
    expect(newSince(ps, null)).toBeNull()
  })

  it('says the counts are of a sample only when the page read fewer lines than the window holds', () => {
    expect(sampleNote(1000, 1362)).toBe('Counts in the newest 1,000 of 1,362 lines')
    expect(sampleNote(1362, 1362)).toBeNull()
    expect(sampleNote(10, null)).toBeNull()
  })
})

describe('the timeline', () => {
  const NOW = Date.parse('2026-12-14T12:00:00Z')
  const at = (min: number) => new Date(NOW - min * 60_000).toISOString()
  const dep = (n: number, status: string, min: number | null, extra = {}) => ({
    id: `d${n}`,
    number: n,
    environment_id: 'e',
    type: 'push',
    status,
    current: false,
    commit: { sha: `${n}`.repeat(40).slice(0, 40), message: `change ${n}\nbody` },
    triggered_by: { user_id: null, api_key_id: null },
    created_at: at((min ?? 0) + 3),
    finished_at: min === null ? null : at(min),
    ...extra,
  })
  const reads = {
    deployments: [
      dep(4, 'ready', 30),
      dep(3, 'failed', 200),
      dep(2, 'replaced', 400, { type: 'rollback', rollback_of: 'd1' }),
      dep(1, 'ready', 5000),
      dep(5, 'needs_action', null),
      dep(6, 'canceled', 10),
    ] as never,
    checks: [
      {
        id: 'c1',
        environment_id: 'e',
        commit: 'abcdef123456',
        checked_at: at(45),
        duration_ms: 1,
        ready: false,
        problems: 2,
        handoff_id: null,
        manifest: null,
      },
    ],
    activity: [
      {
        id: 'a1',
        at: at(60),
        type: 'secret.set',
        summary: 'Set the secret TOKEN in dev.',
        environment_id: 'e',
        actor: { id: 'u', name: 'ana', type: 'user' },
      },
      {
        id: 'a2',
        at: at(61),
        type: 'config.apply',
        summary: 'Applied config version 3.',
        environment_id: 'e',
        actor: { id: 'u', name: 'ana', type: 'user' },
      },
    ],
    versions: [
      {
        number: 3,
        status: 'good' as const,
        deployment_id: null,
        applied_by: 'ana',
        applied_at: at(61),
        restarts: ['app'],
      },
    ],
    scale: [{ at: at(90), group: 'app', from: 1, to: 2, reason: 'cpu' }],
    health: {
      status: 'healthy' as const,
      checked_at: at(0),
      engine: 'ready' as const,
      workers: [],
      events: [
        { at: at(20), type: 'crashloop' as const, worker: 'http', detail: 'http keeps restarting' },
        { at: at(25), type: 'restart' as const, worker: 'http', detail: 'http restarted' },
        { at: at(80), type: 'engine_restart' as const, detail: 'The engine restarted' },
        { at: at(90), type: 'scale' as const, group: 'app', detail: 'repeats the scale list' },
      ],
    },
  }

  it('puts every read on its own track, with the stamps, inside the period only', () => {
    const marks = marksOf(reads, NOW - 24 * HOUR, NOW)
    const of = (id: (typeof TRACKS)[number]['id']) =>
      trackOf(marks, id).map((m) => `${m.stamp}:${m.at === NOW ? '' : Math.round((NOW - m.at) / 60_000)}`)
    expect(TRACKS.map((t) => t.id)).toEqual(['deployments', 'checks', 'config', 'scale', 'health', 'restarts'])
    // #1 is older than the period, #6 was canceled: neither is a mark; #5 waits for a person
    expect(of('deployments')).toEqual(
      ['Rollback:400', 'Failed:200', 'Deploy:30', 'Waiting:3']
        .sort((a, b) => 0 * a.length + 0 * b.length)
        .sort((a, b) => Number(b.split(':')[1]) - Number(a.split(':')[1])),
    )
    expect(of('checks')).toEqual(['Check:45'])
    expect(of('config')).toEqual(['Config:61', 'Secret:60'])
    expect(of('scale')).toEqual(['Scale up:90'])
    // the health's own scale event repeats the scale list: not twice
    expect(of('health')).toEqual(['Engine restart:80', 'Incident:20'])
    expect(of('restarts')).toEqual(['Restart:25'])
    expect(marks.find((m) => m.stamp === 'Failed')).toMatchObject({
      tone: 'alert',
      what: '#3 · change 3 · 3333333',
      deployment: 'd3',
    })
    expect(marks.find((m) => m.stamp === 'Rollback')?.what).toBe('#2 · rollback to #1')
    expect(marks.find((m) => m.stamp === 'Incident')?.tone).toBe('alert')
    // a secret is a change; a check or an incident is not compared
    expect(
      marks
        .filter((m) => m.measured)
        .map((m) => m.stamp)
        .sort(),
    ).toEqual(['Config', 'Deploy', 'Failed', 'Rollback', 'Secret'])
  })

  it('orders marks oldest first on the axis and the changes newest first; a missing read adds nothing', () => {
    const marks = marksOf(reads, NOW - 24 * HOUR, NOW)
    expect(marks.map((m) => m.at)).toEqual([...marks.map((m) => m.at)].sort((a, b) => a - b))
    expect(changesOf(marks).map((m) => m.at)).toEqual([...marks.map((m) => m.at)].sort((a, b) => b - a))
    expect(marksOf({}, 0, NOW)).toEqual([])
    expect(marksOf({ health: null, scale: undefined }, 0, NOW)).toEqual([])
    expect(place(NOW - 12 * HOUR, NOW - 24 * HOUR, NOW)).toBe(50)
    expect(place(NOW + HOUR, NOW - 24 * HOUR, NOW)).toBe(100)
  })

  it('says what a change did to the 5xx share: the hour before it against the hour after', () => {
    const step = 1800
    const since = NOW - 6 * HOUR
    const bucket = (i: number, errors: number) => ({
      start: new Date(since + i * step * 1000).toISOString(),
      requests: 1000,
      errors,
      timed: 1000,
      under_100ms: 0,
      under_300ms: 0,
      under_1200ms: 0,
      under_5s: 0,
    })
    const traffic = (errors: (i: number) => number): EnvTraffic => ({
      period: '24h',
      step_seconds: step,
      since: new Date(since).toISOString(),
      as_of: new Date(NOW).toISOString(),
      buckets: Array.from({ length: 12 }, (_, i) => bucket(i, errors(i))),
    })
    const change = since + 6 * 1800_000 // bucket 6 starts here
    expect(
      errorsCompared(
        traffic((i) => (i < 6 ? 1 : 50)),
        change,
      ),
    ).toMatchObject({ text: '0.1% → 5%', tone: 'err' })
    expect(
      errorsCompared(
        traffic((i) => (i < 6 ? 50 : 1)),
        change,
      ),
    ).toMatchObject({ text: '5% → 0.1%', tone: 'ok' })
    expect(
      errorsCompared(
        traffic(() => 1),
        change,
      ).text,
    ).toBe('=')
    // no hour before it, nothing after it yet, nothing counted: a dash with the reason
    expect(
      errorsCompared(
        traffic(() => 1),
        since + 1800_000,
      ),
    ).toMatchObject({ text: '—' })
    expect(
      errorsCompared(
        traffic(() => 1),
        NOW - 10 * 60_000,
      ),
    ).toMatchObject({ text: '—' })
    expect(errorsCompared({ ...traffic(() => 1), as_of: null }, change)).toMatchObject({ text: '—' })
    expect(errorsCompared(null, change).text).toBe('—')
  })
})

describe('the view is in the address', () => {
  it('reads from a context, drops what is not a view, and the first view has none', () => {
    expect(routeFromContext({ at: 'env', env: 'e', view: 'timeline' })).toMatchObject({ at: 'env', view: 'timeline' })
    expect(routeFromContext({ at: 'env', env: 'e', view: 'nope' })).not.toHaveProperty('view')
    expect(routeFromContext({ at: 'logs', env: 'e', view: 'explore', level: 'warn' })).toMatchObject({
      view: 'explore',
      level: 'warn',
    })
    expect(routeFromContext({ at: 'logs', env: 'e', view: 'timeline' })).not.toHaveProperty('view')
  })

  it('Back from a deployment opened in the Timeline lands on the Timeline', () => {
    const s = base
    const env = s.project?.environments[0].id ?? ''
    const path = pathOf({ at: 'env', env, deploy: 'x', view: 'timeline' }, s)
    expect(path.at(-2)?.to).toEqual({ at: 'env', env, view: 'timeline' })
    expect(pathOf({ at: 'env', env, deploy: 'x' }, s).at(-2)?.to).toEqual({ at: 'env', env })
  })
})

const settle = async () => {
  for (let i = 0; i < 5; i++) await flush()
}
const toggle = (name: string) =>
  [...el.querySelectorAll('[data-segmented] button')].find((b) => b.textContent === name) as HTMLElement

describe('Overview: Health and Timeline', () => {
  const b = boards['env-page']
  const cloud = {
    ...b.cloud,
    [apiPath('/machines/scale-events', DEV.id)]: {
      events: [{ at: T(90), group: 'app', from: 1, to: 2, reason: 'cpu' }],
      next_cursor: null,
    },
    [`/teams/${TEAM.id}/projects/${base.project?.cloud_project?.id}/activity`]: { entries: [], next_cursor: null },
    [apiPath('/config/versions', DEV.id)]: {
      versions: [
        { number: 3, status: 'good', deployment_id: null, applied_by: 'ana', applied_at: T(61), restarts: ['app'] },
      ],
    },
  }

  it('opens the Timeline from the toggle: the tracks, the changes and what each did; Health again drops the view', async () => {
    const h = await mount(b.status, ctx(b.context), cloudAnswers(cloud))
    await settle()
    expect(toggle('Health').getAttribute('aria-selected')).toBe('true')
    expect(el.querySelector('.tl')).toBeNull()
    await click(toggle('Timeline'))
    await settle()
    expect(el.querySelector('.tl')).toBeTruthy()
    const tracks = [...el.querySelectorAll('.tl-track:not(.tl-axis) .tl-label')].map((n) => n.textContent)
    expect(tracks).toEqual(TRACKS.map((t) => t.label))
    // each deployment that went live or failed in the last 24 hours, newest first, with its stamp
    const rows = [...el.querySelectorAll('.tl-change')].map((r) => r.textContent ?? '')
    expect(rows[0]).toContain('Deploy')
    expect(rows[0]).toContain('#6')
    expect(rows.some((r) => r.startsWith('Failed') && r.includes('#2'))).toBe(true)
    expect(rows.some((r) => r.includes('v3 applied'))).toBe(true)
    // `/events` is a stream the worker cannot read: nothing asks for it
    expect(h.calls.some((c) => String(c.payload?.path).endsWith('/events'))).toBe(false)
    await click(toggle('Health'))
    await settle()
    expect(el.querySelector('.tl')).toBeNull()
  })

  it('opens on the Timeline from an address with the view, and says nothing happened when nothing did', async () => {
    await mount(
      b.status,
      ctx({ ...b.context, view: 'timeline' }),
      cloudAnswers({
        ...cloud,
        [apiPath('/deployments', DEV.id)]: { deployments: [], next_cursor: null },
        [apiPath('/machines/scale-events', DEV.id)]: { events: [], next_cursor: null },
        [apiPath('/config/versions', DEV.id)]: { versions: [] },
      }),
    )
    await settle()
    expect(el.querySelector('.tl')).toBeTruthy()
    expect(el.textContent).toContain('Nothing happened on')
  })

  it('says which read failed and leaves its track out', async () => {
    const { [apiPath('/machines/scale-events', DEV.id)]: _gone, ...rest } = cloud
    await mount(b.status, ctx({ ...b.context, view: 'timeline' }), cloudAnswers(rest))
    await settle()
    expect(el.textContent).toContain("Scale events couldn't be read")
    expect(btn('Try again')).toBeTruthy()
  })
})

describe('Logs: Console and Explore', () => {
  const b = logBoards['env-logs']
  const fn = cloudAnswers(b.cloud)['iii-cloud::api']
  const logsPath = apiPath('/logs', DEV.id)
  // Before #17 went live (10:55): the one pattern that was already there
  const before = {
    lines: [
      {
        time: '2026-11-27T09:00:00Z',
        source: 'worker',
        group: 'app',
        worker: 'http',
        level: 'error',
        message: 'engine WebSocket connect failed: Connection refused (os error 11)',
      },
    ],
    next_cursor: null,
  }
  const answers = {
    'iii-cloud::api': (p: Record<string, unknown>) =>
      String(p.path) === logsPath && (p.query as Record<string, string> | undefined)?.until
        ? { status: 200, body: before }
        : fn(p),
  }
  const stamps = () => [...el.querySelectorAll('.lx-pattern .cl-stamp')].map((s) => s.textContent)

  // The boards are of 27 Nov, read on 29 Nov: #17 went live inside the 7 days iii cloud keeps.
  const now = () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(Date.parse('2026-11-29T03:20:00Z'))
  }

  it('Explore is a toggle first in the controls: patterns with count, level, workers; the sample note; NEW SINCE', async () => {
    now()
    await board('env-logs', {}, answers)
    await settle()
    expect(el.querySelector('.lx')).toBeNull()
    expect(el.querySelector('.lg-controls [data-segmented]')).toBeTruthy()
    await click(toggle('Explore'))
    await settle()
    const rows = [...el.querySelectorAll('.lx-pattern')]
    expect(rows.length).toBeGreaterThan(3)
    expect(rows[0].textContent).toContain('err')
    expect(el.querySelector('.lx-say')?.textContent).toMatch(/Counts in the newest 10 of 204 lines$/)
    // the lines read: the http pattern was there before #17, the others are new
    expect(stamps().length).toBe(rows.length - 1)
    expect(stamps().every((s) => s === 'New since #17')).toBe(true)
    expect(el.textContent).toContain('before #17')
  })

  it('a pattern opens its lines; the Patterns and Lines tabs; Console again leaves the view', async () => {
    now()
    await mount(b.status, ctx({ ...b.context, view: 'explore' }), answers)
    await settle()
    expect(el.querySelector('.lx')).toBeTruthy()
    const first = el.querySelector('.lx-pattern-btn') as HTMLElement
    const words = first.querySelector('.lx-template')?.textContent
    await click(first)
    expect(el.querySelector('.lx-picked')?.textContent).toContain(words ?? '?')
    expect(el.querySelectorAll('.lx-line').length).toBe(1)
    await click(el.querySelector('.lx-x'))
    expect(el.querySelectorAll('.lx-line').length).toBe(10)
    await click([...el.querySelectorAll('.cl-ftab')].find((b) => b.textContent?.startsWith('Patterns')))
    expect(el.querySelector('.lx-patterns')).toBeTruthy()
    await click(toggle('Console'))
    await settle()
    expect(el.querySelector('.lx')).toBeNull()
  })

  it('says so when there is nothing to group', async () => {
    await mount(
      b.status,
      ctx({ ...b.context, view: 'explore' }),
      cloudAnswers({ ...b.cloud, [logsPath]: { lines: [], next_cursor: null } }),
    )
    await settle()
    expect(el.textContent).toContain('No lines to group')
  })
})
