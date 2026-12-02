// The Logs page (canvas Logs1, Logs2, Phone-Logs): filters are iii cloud's query, Follow is pushed and never polled,
// a trace is drawn from its lines alone, and the places that lead here.
import { act } from 'react'
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/index'
import { LOGS_NOW, TRACE } from '../fixtures/logs'
import { hubOf } from '../hub'
import { keeps, lanesOf, logsQuery, offsetOf, plain, windowOf } from '../loglines'
import { type LogsFilter, pathOf, routeFromContext } from '../route'
import type { Status } from '../types'
import { push } from './host'
import {
  board,
  btn,
  byText,
  click,
  cloudAnswers,
  ctx,
  el,
  flush,
  mount,
  root,
  text,
  type,
  ui,
  usePage,
  where,
} from './util'

usePage()
// The boards are in the person's time of the canvas (UTC−3).
beforeAll(() => void vi.stubEnv('TZ', 'America/Sao_Paulo'))
afterAll(() => void vi.unstubAllEnvs())
afterEach(() => {
  vi.useRealTimers()
  ui.narrow = false
})
const at = (iso: string) => {
  vi.useFakeTimers({ toFake: ['Date'] })
  vi.setSystemTime(Date.parse(iso))
}

type H = Awaited<ReturnType<typeof board>>
const reads = (h: H, tail: string) =>
  h.calls
    .filter((c) => c.id === 'iii-cloud::api' && String(c.payload?.path).endsWith(tail))
    .map((c) => (c.payload?.query ?? {}) as Record<string, string>)
const logsRead = (h: H) => reads(h, '/logs').at(-1)
const follows = (h: H) => h.calls.filter((c) => c.id === 'iii-cloud::logs::follow')
const unfollows = (h: H) => h.calls.filter((c) => c.id === 'iii-cloud::logs::unfollow')
const choose = (label: string, value: string) =>
  act(async () => {
    const select = el.querySelector(`select[aria-label="${label}"]`) as HTMLSelectElement
    select.value = value
    select.dispatchEvent(new Event('change', { bubbles: true }))
  })
const pushLine = (h: H, line: Record<string, unknown>) =>
  act(async () =>
    push(h, 'logs', {}, { type: 'line', line: { deployment_id: 'dep-17', group: 'app', source: 'worker', ...line } }),
  )
const rows = () => [...el.querySelectorAll('.iii-cloud-lrow, .iii-cloud-logs-gap')].map((r) => r.textContent ?? '')

describe('the filter, as iii cloud is asked', () => {
  it('is a query: the level and the period, and the same for the histogram', () => {
    const w = windowOf({ level: 'warn' }, LOGS_NOW, null)
    expect(w).toEqual({ since: '2026-11-26T03:20:00.000Z' })
    expect(logsQuery({ level: 'warn', q: 'refused', worker: 'http', deploy: 'dep-17', source: 'worker' }, w)).toBe(
      '?level=warn&source=worker&worker=http&deployment_id=dep-17&q=refused&since=2026-11-26T03%3A20%3A00.000Z',
    )
    expect(windowOf({}, LOGS_NOW, null)).toEqual({ since: '2026-11-26T03:20:00.000Z' })
    // 7 days is all iii cloud keeps, a deployment's or a trace's lines are read whole, `live` is since what serves.
    expect(windowOf({ period: '7d' }, LOGS_NOW, null)).toEqual({})
    expect(windowOf({ deploy: 'dep-17' }, LOGS_NOW, null)).toEqual({})
    expect(windowOf({ trace: TRACE, period: '1h' }, LOGS_NOW, null)).toEqual({})
    expect(windowOf({ period: 'live' }, LOGS_NOW, '2026-11-27T10:55:00Z')).toEqual({ since: '2026-11-27T10:55:00Z' })
    expect(windowOf({ since: 'a', until: 'b', period: '1h' }, LOGS_NOW, null)).toEqual({ since: 'a', until: 'b' })
  })

  it('keeps the pushed lines the page is filtered to, and none of a window that ended', () => {
    const l = {
      worker: 'http',
      source: 'worker',
      level: 'warn',
      message: 'Took 2 s',
      deployment_id: 'd1',
      time: '2026-11-29T03:00:00Z',
    }
    const f: LogsFilter = { level: 'warn', worker: 'http', q: 'took' }
    expect(keeps(l, f, {})).toBe(true)
    expect(keeps({ ...l, level: 'info' }, f, {})).toBe(false)
    expect(keeps({ ...l, worker: 'db' }, f, {})).toBe(false)
    expect(keeps({ ...l, message: 'ok' }, f, {})).toBe(false)
    expect(keeps(l, { deploy: 'd2' }, {})).toBe(false)
    expect(keeps(l, {}, { since: '2026-11-29T04:00:00Z' })).toBe(false)
    expect(keeps(l, {}, { until: '2026-11-29T04:00:00Z' })).toBe(false)
  })

  it('says a tracing logger line without its timestamp, level and target; draws a trace from first to last line', () => {
    expect(plain('2026-11-27T10:56:51.643576Z ERROR iii_helpers::observability: engine WebSocket connect failed')).toBe(
      'engine WebSocket connect failed',
    )
    expect(plain('[07:56:43.513 PM] [INFO] iii_http::handler [CALLED] Endpoint GET /health 200 (2ms)')).toBe(
      '[CALLED] Endpoint GET /health 200 (2ms)',
    )
    expect(plain('GET /v1 took 2 s')).toBe('GET /v1 took 2 s')
    expect(plain(`${String.fromCharCode(27)}[31mfailed${String.fromCharCode(27)}[0m to start`)).toBe('failed to start')
    expect(
      plain(
        '{"timestamp":"2026-11-27T10:59:30.5Z","level":"WARN","fields":{"message":"Worker WebSocket read failed","peer":"10.0.0.1"},"target":"iii::engine"}',
      ),
    ).toBe('Worker WebSocket read failed')
    expect(plain('{not json')).toBe('{not json')
    const t = (time: string, worker: string) => ({ time, worker, message: 'm' })
    const { lanes, start, end } = lanesOf([
      t('2026-11-27T10:00:01.500Z', 'b'),
      t('2026-11-27T10:00:00Z', 'a'),
      t('2026-11-27T10:00:03Z', 'b'),
    ])
    expect(end - start).toBe(3000)
    expect(lanes).toEqual([
      { name: 'a', lines: 1, from: 0, to: 0 },
      { name: 'b', lines: 2, from: 1500, to: 3000 },
    ])
    expect([0, 12, 1980, 2410].map(offsetOf)).toEqual(['+0 ms', '+12 ms', '+1.98 s', '+2.41 s'])
  })

  it('has a route that reads from a context and a path that ends in Logs', () => {
    expect(
      routeFromContext({ at: 'logs', env: 'e1', level: 'warn', trace: TRACE, period: 'bogus', source: 'nope' }),
    ).toMatchObject({
      at: 'logs',
      env: 'e1',
      level: 'warn',
      trace: TRACE,
      period: undefined,
      source: undefined,
    })
    const s = {
      project: { cloud_project: { name: 'registry' }, environments: [{ id: 'e1', name: 'dev' }] },
    } as never
    expect(pathOf({ at: 'logs', env: 'e1' }, s).map((p) => p.label)).toEqual(['Home', 'registry · dev', 'Logs'])
  })
})

describe('the page', () => {
  it('opens on warnings and errors of the last 3 days, newest first, in the person’s time', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await flush()
    expect(logsRead(h)).toMatchObject({ level: 'warn', since: '2026-11-26T03:20:00.000Z' })
    expect(reads(h, '/logs/histogram').at(-1)).toMatchObject({ level: 'warn', since: '2026-11-26T03:20:00.000Z' })
    expect(rows()[0]).toBe('27 Nov 07:59:30warnengineWorker WebSocket read failed#17')
    expect(rows()[3]).toContain('GET /v1/workers/storage took 2.41 s')
    expect(rows()[3]).toContain('trace 4f1c9a2e')
    // The row says the line's text, not the logger's prefix; the opened line says all of it.
    expect(rows()[4]).toBe(
      '27 Nov 07:56:51errorsecretsengine WebSocket connect failed: Connection refused (os error 111)#17',
    )
    expect(text()).toContain('your time (UTC−3)')
    expect(text()).toContain('6 errors · 198 warnings')
    expect(text()).toContain('#17 live · 07:55')
    expect(text()).toContain('10 of 204 lines')
    expect(byText('a', 'These lines in iii cloud')?.getAttribute('href')).toBe(
      'https://cloud.iii.dev/iii/registry/dev/logs',
    )
    // Nothing reads on a timer: the page answers once for the lines and once for the histogram.
    expect(reads(h, '/logs')).toHaveLength(1)
    expect(reads(h, '/logs/histogram')).toHaveLength(1)
  })

  it('turns a filter into the query: level, source, deploy, period, text', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await choose('Level', 'error')
    expect(logsRead(h)?.level).toBe('error')
    await choose('Source', 'build')
    expect(logsRead(h)).toMatchObject({ level: 'error', source: 'build' })
    await choose('Deploy', 'dep-16')
    expect(logsRead(h)).toMatchObject({ deployment_id: 'dep-16' })
    expect(logsRead(h)?.since).toBeUndefined()
    await click(btn('24 h'))
    expect(logsRead(h)?.since).toBe('2026-11-28T03:20:00.000Z')
    await click(btn('Since #17 went live'))
    expect(logsRead(h)?.since).toBe('2026-11-27T10:55:00Z')
    const input = el.querySelector('input[aria-label="Search the lines"]')
    await type(input, 'refused')
    expect(logsRead(h)?.q).toBeUndefined()
    await act(async () => void input?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    expect(logsRead(h)?.q).toBe('refused')
    await choose('Level', 'all')
    expect(logsRead(h)?.level).toBeUndefined()
  })

  it('reads one hour when its bar is clicked, with a chip that takes it off; the errors count is the errors shortcut', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    const bar = el.querySelector('button[aria-label^="27 Nov 07:00–08:00"]') as HTMLElement
    expect(bar.getAttribute('aria-label')).toBe('27 Nov 07:00–08:00: 2 errors · 69 warnings')
    await click(bar)
    expect(logsRead(h)).toMatchObject({ since: '2026-11-27T10:00:00.000Z', until: '2026-11-27T11:00:00.000Z' })
    expect(text()).toContain('27 Nov 07:00 – 08:00')
    await click(el.querySelector('button[aria-label="Remove the time window"]'))
    expect(logsRead(h)?.until).toBeUndefined()
    await choose('Level', 'all')
    await click(byText('button', '6 errors'))
    expect(logsRead(h)?.level).toBe('error')
  })

  it('reads older lines by the cursor, and the page says how many it holds', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs', {}, {})
    await click(btn('Older'))
    expect(logsRead(h)).toMatchObject({ cursor: 'c1' })
    // The fixture answers the same page: the lines are the same ones, so none is shown twice.
    expect(rows().filter((r) => r.includes('cache-http'))).toHaveLength(2)
  })

  it('opens a line with all of it, and says the engine restarted just before it when health recorded it', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[4])
    const d = el.querySelector('.iii-cloud-ldetail')?.textContent ?? ''
    expect(d).toContain('2026-11-27T10:56:51.643576Z ERROR iii_helpers::observability: engine WebSocket connect failed')
    expect(d).toContain('Deploy #17 · 98a3223')
    expect(d).toContain('Worker secrets, group app')
    expect(d).toContain('27 Nov 07:56:51.643 · 10:56:51 UTC')
    expect(d).toContain('No trace')
    expect(d).toContain('The engine restarted at 07:56:49, 2 s before this line (health).')
    await click(btn('Only secrets'))
    expect(logsRead(h)?.worker).toBe('secrets')
    expect(text()).toContain('worker secrets')
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[0])
    await click(btn('Lines around it'))
    expect(logsRead(h)).toMatchObject({ since: '2026-11-27T10:58:30.000Z', until: '2026-11-27T11:00:30.000Z' })
    expect(logsRead(h)?.level).toBeUndefined()
  })
})

describe('Follow', () => {
  it('opens one follow, shows the lines as filtered at the top, the gap and the end, and closes on Stop', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    expect(follows(h)).toHaveLength(0)
    await click(btn('Follow'))
    expect(follows(h)).toHaveLength(1)
    expect(follows(h)[0].payload).toMatchObject({ environment_id: DEV.id })
    expect(follows(h)[0].payload).not.toHaveProperty('worker')
    expect(btn('Following live')).toBeTruthy()
    // Starting reads once more, so no line falls between the read and the follow.
    expect(reads(h, '/logs')).toHaveLength(2)
    const line = { worker: 'http', level: 'warn', message: 'GET /v1/search took 1.2 s' }
    await pushLine(h, { ...line, time: '2026-11-29T03:20:04Z' })
    await pushLine(h, { ...line, level: 'info', message: 'info stays out', time: '2026-11-29T03:20:05Z' })
    await act(async () => push(h, 'logs', {}, { type: 'gap', missed: 12 }))
    await pushLine(h, { ...line, message: 'after the gap', time: '2026-11-29T03:20:09Z' })
    // Another worker's line reaches the stream late: it takes its place by its time, still above the gap.
    await pushLine(h, { ...line, worker: 'db', message: 'late, older', time: '2026-11-29T03:20:06Z' })
    expect(rows().slice(0, 4)).toEqual([
      '29 Nov 00:20:09warnhttpafter the gap#17',
      '29 Nov 00:20:06warndblate, older#17',
      'iii cloud dropped 12 lines here',
      '29 Nov 00:20:04warnhttpGET /v1/search took 1.2 s#17',
    ])
    expect(text()).not.toContain('info stays out')
    // It reads nothing else: the page held the lines it was given.
    expect(reads(h, '/logs')).toHaveLength(2)
    await click(btn('Following live'))
    expect(unfollows(h)).toHaveLength(1)
    expect(unfollows(h)[0].payload?.follow_id).toBe(follows(h)[0].payload?.follow_id)
    expect(btn('Follow')).toBeTruthy()
  })

  it('says why it ended, in words, and Follow again opens another', async () => {
    const h = await board('env-logs')
    await click(btn('Follow'))
    await act(async () => push(h, 'logs', {}, { type: 'end', reason: 'time_limit' }))
    expect(text()).toContain('Following stopped')
    expect(text()).toContain('Following stops after 30 minutes')
    expect(unfollows(h)).toHaveLength(1)
    await click(btn('Follow again'))
    expect(follows(h)).toHaveLength(2)
    expect(btn('Following live')).toBeTruthy()
    await act(async () => push(h, 'logs', {}, { type: 'end', reason: 'not_allowed' }))
    expect(text()).toContain('not allowed to follow')
    await act(async () => root.unmount())
  })

  it('closes the follow when the page goes away, and follows only the worker it is filtered to', async () => {
    const h = await board('env-logs')
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[4])
    await click(btn('Only secrets'))
    await click(btn('Follow'))
    expect(follows(h).at(-1)?.payload).toMatchObject({ worker: 'secrets' })
    await act(async () => root.unmount())
    expect(unfollows(h).at(-1)?.payload?.follow_id).toBe(follows(h).at(-1)?.payload?.follow_id)
  })

  it('on a phone says when the last line came, with Stop at the bottom', async () => {
    ui.narrow = true
    const h = await board('env-logs-phone')
    expect(el.querySelector('[role=status]')?.textContent).toContain('Not following')
    await click(btn('Follow'))
    for (const e of [
      { type: 'gap', missed: 12 },
      {
        type: 'line',
        line: {
          time: '2026-11-27T10:59:03Z',
          worker: 'engine',
          source: 'engine',
          level: 'warn',
          message: 'dropping frames',
          deployment_id: 'dep-17',
        },
      },
      {
        type: 'line',
        line: {
          time: '2026-11-27T10:59:30Z',
          worker: 'engine',
          source: 'engine',
          level: 'warn',
          message: 'Worker WebSocket read failed',
          deployment_id: 'dep-17',
        },
      },
    ])
      await act(async () => push(h, 'logs', {}, e))
    expect(el.querySelector('[role=status]')?.textContent).toContain(
      'Followinglive from iii cloud · last line 07:59:30',
    )
    expect(btn('Stop')).toBeTruthy()
    expect(text()).toContain('iii cloud dropped 12 lines here')
    expect(el.querySelector('.iii-cloud-logs-day')).toBeNull()
    await click(btn('Stop'))
    expect(unfollows(h)).toHaveLength(1)
  })
})

describe('the phone bar while iii cloud does not answer', () => {
  it('says following is not live, instead of "live from iii cloud"', async () => {
    ui.narrow = true
    const b = boards['env-logs-phone']
    let down = false
    const status = () => {
      if (down) throw new Error('worker gone')
      return b.status
    }
    const h = await mount(status as unknown as Status, ctx(b.context), cloudAnswers(b.cloud ?? {}))
    await click(btn('Follow'))
    await act(async () =>
      push(
        h,
        'logs',
        {},
        {
          type: 'line',
          line: {
            time: '2026-11-27T10:59:30Z',
            worker: 'engine',
            source: 'engine',
            level: 'warn',
            message: 'x',
            deployment_id: 'dep-17',
          },
        },
      ),
    )
    expect(el.querySelector('[role=status]')?.textContent).toContain('live from iii cloud')
    down = true
    await act(async () => void (await hubOf(h.host).refresh(true)))
    const bar = el.querySelector('.iii-cloud-logs-bar')?.textContent ?? ''
    expect(bar).toContain("iii cloud isn't answering")
    expect(bar).not.toContain('live from iii cloud')
  })
})

describe('a trace', () => {
  it('shows what the lines say: a header, a bar per worker, the lines oldest first with their offset', async () => {
    const h = await board('env-logs-trace')
    expect(logsRead(h)).toMatchObject({ trace_id: TRACE })
    expect(logsRead(h)?.since).toBeUndefined()
    expect(reads(h, '/logs/histogram')).toHaveLength(0)
    expect(text()).toContain('Trace 4f1c9a2e')
    expect(text()).toContain('27 Nov 07:58:09.771 → 07:58:12.182 · 2.41 s · 4 workers · 8 lines')
    const lanes = [...el.querySelectorAll('.iii-cloud-lane')].map((l) => l.textContent)
    expect(lanes.slice(0, 4)).toEqual([
      'http3 lines+0 ms → +2.41 s',
      'registry2 lines+12 ms → +2.06 s',
      'database2 lines+40 ms → +1.98 s',
      'state1 line+1.99 s',
    ])
    expect(text()).toContain('From the lines alone')
    expect(rows()[0]).toBe('07:58:09.771infohttp→ GET /v1/workers/storage+0 ms')
    expect(rows()[7]).toBe('07:58:12.182infohttp← 200 in 2.41 s, 1.2 kB+2.41 s')
    expect(text()).toContain('8 lines: all of this trace')
    expect(byText('button', 'trace 4f1c9a2e')).toBeUndefined()
    expect(el.querySelector('button[aria-label="Remove the trace filter"]')).toBeTruthy()
  })

  it('goes back to every line, and copies the id', async () => {
    const writeText = vi.fn(async () => undefined)
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true })
    const h = await board('env-logs-trace')
    await click(btn('Copy the trace id'))
    expect(writeText).toHaveBeenCalledWith(TRACE)
    expect(text()).toContain('Copied')
    await click(btn('Back to every line'))
    expect(logsRead(h)?.trace_id).toBeUndefined()
    expect(text()).not.toContain('Trace 4f1c9a2e')
    // and back in: the chip on a line opens its trace
    await click(btn('Open trace 4f1c9a2e'))
    expect(logsRead(h)).toMatchObject({ trace_id: TRACE })
  })
})

describe('the places that lead here', () => {
  it('the environment’s Logs cell reads warnings and errors on the page, not in the console', async () => {
    // 30 minutes on: what went live is past its first 10, so the deployment card shows, with Logs at its foot.
    at(new Date(Date.now() + 30 * 60_000).toISOString())
    const h = await board('env-page')
    for (let i = 0; i < 5; i++) await flush()
    await click(byText('button', 'Logs'))
    expect(where()).toBe('Home / registry · dev / Logs')
    expect(logsRead(h)?.level).toBe('warn')
  })

  it('on a phone the deployment card keeps its way to the Logs', async () => {
    ui.narrow = true
    at(new Date(Date.now() + 30 * 60_000).toISOString())
    const h = await board('env-page')
    for (let i = 0; i < 5; i++) await flush()
    await click(byText('button', 'Logs'))
    expect(logsRead(h)?.level).toBe('warn')
  })

  it('a failed deployment’s record reads its own lines', async () => {
    const h = await board('manage-deploys-failed')
    await click(byText('button', "Open #2's lines in Logs"))
    expect(logsRead(h)?.deployment_id).toBe('dep-2')
    expect(logsRead(h)?.since).toBeUndefined()
  })
})
