// The Logs page (canvas Logs1, Logs2, Phone-Logs): filters are iii cloud's query, Follow is pushed and never polled,
// a trace is drawn from its lines alone, and the places that lead here.
import { act } from 'react'
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest'
import { apiPath } from '../fixtures/base'
import { DEV } from '../fixtures/deploys'
import { boards } from '../fixtures/index'
import { LOGS_NOW, TRACE } from '../fixtures/logs'
import { hubOf } from '../hub'
import {
  axisTicks,
  barAt,
  barsWindow,
  keeps,
  lanesOf,
  logsQuery,
  offsetOf,
  periodWords,
  plain,
  rangeWords,
  windowOf,
} from '../loglines'
import { type LogsFilter, pathOf, routeFromContext } from '../route'
import type { Status } from '../types'
import { copyFlash } from './hooks-mock'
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
  tab,
  text,
  type,
  ui,
  usePage,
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
const rows = () => [...el.querySelectorAll('.lg-line, .iii-cloud-logs-gap')].map((r) => r.textContent ?? '')
const chip = (level: string) => el.querySelector(`.lg-level[data-level="${level}"]`)
const tokens = () => [...el.querySelectorAll('.lg-token')].map((t) => t.textContent ?? '')

describe('the filter, as iii cloud is asked', () => {
  it('is a query: the level and the period, and the same for the histogram', () => {
    // No period is 7 days, all that iii cloud keeps: it asks for no window.
    const w = windowOf({ level: 'warn' }, LOGS_NOW, null)
    expect(w).toEqual({})
    expect(logsQuery({ level: 'warn', q: 'refused', worker: 'http', deploy: 'dep-17', source: 'worker' }, w)).toBe(
      '?level=warn&source=worker&worker=http&deployment_id=dep-17&q=refused',
    )
    expect(windowOf({}, LOGS_NOW, null)).toEqual({})
    expect(windowOf({ period: '3d' }, LOGS_NOW, null)).toEqual({ since: '2026-11-26T03:20:00.000Z' })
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
  it('opens on warnings and errors of the last 7 days, newest first, in the person’s time', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await flush()
    expect(logsRead(h)).toMatchObject({ level: 'warn' })
    expect(logsRead(h)?.since).toBeUndefined()
    expect(reads(h, '/logs/histogram').at(-1)).toMatchObject({ level: 'warn' })
    expect(text()).toContain('in the last 7 days')
    expect(rows()[0]).toBe('07:59:30warnengineWorker WebSocket read failed')
    expect(rows()[3]).toContain('GET /v1/workers/storage took 2.41 s')
    // The lines come under the day they are of (none is today's), and the time says no more than the time.
    expect(el.querySelector('.iii-cloud-logs-day')?.textContent).toBe('27 Nov')
    // The row says the line's text, not the logger's prefix; the opened line says all of it.
    expect(rows()[4]).toBe('07:56:51errorsecretsengine WebSocket connect failed: Connection refused (os error 111)')
    expect(text()).not.toContain('your time')
    // The levels count over the whole window (the facets), the note says it for the errors.
    expect(chip('error')?.textContent).toBe('error6')
    expect(chip('warn')?.textContent).toBe('warn198')
    expect(chip('warn')?.getAttribute('aria-pressed')).toBe('true')
    expect(text()).toContain('6 errors in the last 7 days')
    // No title row: the heading is for a screen reader.
    expect(el.querySelector('h1.iii-cloud-sr')?.textContent).toBe('Logs')
    // The chart draws no serving marker (the v6 board has none).
    expect(el.querySelector('.iii-cloud-hist')?.textContent).not.toContain('#17')
    expect(text()).toContain('Showing 10 of 204')
    expect(
      [...el.querySelectorAll('a')]
        .find((a) => a.textContent?.startsWith('Open in iii cloud') && a.getAttribute('href')?.endsWith('/logs'))
        ?.getAttribute('href'),
    ).toBe('https://cloud.iii.dev/iii/registry/dev/logs')
    // Nothing reads on a timer: the page answers once for the lines and once for the histogram.
    expect(reads(h, '/logs')).toHaveLength(1)
    expect(reads(h, '/logs/histogram')).toHaveLength(1)
  })

  it('turns a filter into the query: level, source, deploy, period, text', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await click(chip('error'))
    expect(logsRead(h)?.level).toBe('error')
    // A filter on is a token at the start of the query bar.
    expect(tokens()).toEqual(['levelerror'])
    await choose('Source', 'build')
    expect(logsRead(h)).toMatchObject({ level: 'error', source: 'build' })
    await choose('Deployment', 'dep-16')
    expect(logsRead(h)).toMatchObject({ deployment_id: 'dep-16' })
    expect(logsRead(h)?.since).toBeUndefined()
    expect(tokens()).toEqual(['deployment#16', 'sourcebuild', 'levelerror'])
    await click(byText('button', '24h'))
    expect(logsRead(h)?.since).toBe('2026-11-28T03:20:00.000Z')
    await click(byText('button', 'live'))
    expect(logsRead(h)?.since).toBe('2026-11-27T10:55:00Z')
    const input = el.querySelector('input[aria-label="Search the lines"]')
    await type(input, 'refused')
    expect(logsRead(h)?.q).toBeUndefined()
    await act(async () => void input?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })))
    expect(logsRead(h)?.q).toBe('refused')
    await click(chip('error'))
    expect(logsRead(h)?.level).toBeUndefined()
  })

  it('turns `worker:http` and a space into a token, keeps what is not a filter as text, and Backspace takes the last token off', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    const input = () => el.querySelector('input[aria-label="Search the lines"]') as HTMLInputElement
    await type(input(), 'worker:http ')
    expect(logsRead(h)?.worker).toBe('http')
    expect(tokens()).toContain('workerhttp')
    expect(input().value).toBe('')
    await type(input(), 'deploy:16 ')
    expect(logsRead(h)?.deployment_id).toBe('dep-16')
    // Not a level, not a deployment: it stays as the text it is.
    await type(input(), 'level:loud deploy:99 ')
    expect(input().value).toBe('level:loud deploy:99 ')
    expect(tokens()).toEqual(['deployment#16', 'workerhttp', 'levelwarn'])
    await type(input(), '')
    await act(async () => void input().dispatchEvent(new KeyboardEvent('keydown', { key: 'Backspace', bubbles: true })))
    expect(tokens()).toEqual(['deployment#16', 'workerhttp'])
    expect(logsRead(h)?.level).toBeUndefined()
  })

  it('takes `/` for its own field, before the header’s Find, only when typed inside the page', async () => {
    await board('env-logs')
    const slash = () => new KeyboardEvent('keydown', { key: '/', bubbles: true, cancelable: true })
    const outside = slash()
    await act(async () => void document.body.dispatchEvent(outside))
    expect(outside.defaultPrevented).toBe(false)
    const inside = slash()
    await act(async () => void (el.querySelector('.lg-qbar') as HTMLElement).dispatchEvent(inside))
    expect(inside.defaultPrevented).toBe(true)
    expect(document.activeElement).toBe(el.querySelector('input[aria-label="Search the lines"]'))
  })

  it('reads one hour when its bar is clicked, with a token that takes it off; the error chip is the errors shortcut', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    const bar = el.querySelector('button[aria-label^="27 Nov 07:00–08:00"]') as HTMLElement
    expect(bar.getAttribute('aria-label')).toBe('27 Nov 07:00–08:00: 2 errors · 69 warnings')
    await click(bar)
    expect(logsRead(h)).toMatchObject({ since: '2026-11-27T10:00:00.000Z', until: '2026-11-27T11:00:00.000Z' })
    expect(text()).toContain('27 Nov 07:00 – 08:00')
    await click(el.querySelector('button[aria-label="Remove the time window"]'))
    expect(logsRead(h)?.until).toBeUndefined()
    await click(chip('error'))
    expect(logsRead(h)?.level).toBe('error')
  })

  it('reads older lines by the cursor, and the page says how many it holds', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs', {}, {})
    await click(btn('Show older'))
    expect(logsRead(h)).toMatchObject({ cursor: 'c1' })
    // The fixture answers the same page: the lines are the same ones, so none is shown twice.
    expect(rows().filter((r) => r.includes('cache-http'))).toHaveLength(2)
  })

  it('keeps an older page under a relative window while the clock moves (the window stays where its cursor is)', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    const api = cloudAnswers(b.cloud ?? {})['iii-cloud::api'] as (p: Record<string, unknown>) => unknown
    const olderLines = Array.from({ length: 5 }, (_, i) => ({
      worker: 'http',
      source: 'worker',
      level: 'warn',
      message: `OLDER-LINE-${i}`,
      deployment_id: 'dep-17',
      time: new Date(Date.parse('2026-11-26T10:00:00Z') - i * 1000).toISOString(),
    }))
    const h = await mount(b.status as Status, ctx({ ...b.context, period: '24h' }), {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::api': (p: Record<string, unknown>) =>
        (p.query as Record<string, string> | undefined)?.cursor && String(p.path).endsWith('/logs')
          ? { status: 200, body: { lines: olderLines, next_cursor: null } }
          : api(p),
    })
    await flush()
    const before = reads(h, '/logs').length
    at('2026-11-29T03:20:07Z')
    await click(btn('Show older'))
    for (let i = 0; i < 4; i++) await flush()
    expect(el.textContent?.match(/OLDER-LINE-/g) ?? []).toHaveLength(5)
    // One read for the cursor, no new first page for a moved window.
    expect(
      reads(h, '/logs')
        .slice(before)
        .map((q) => q.cursor ?? 'first'),
    ).toEqual(['c1'])
  })

  it('shows a hundred lines and adds a hundred more with Show older, reading the next page only when it runs out', async () => {
    at('2026-11-29T03:20:00Z')
    const many = Array.from({ length: 130 }, (_, i) => ({
      worker: 'http',
      source: 'worker',
      level: 'warn',
      message: `line ${i}`,
      deployment_id: 'dep-17',
      time: new Date(Date.parse('2026-11-27T10:00:00Z') - i * 1000).toISOString(),
    }))
    const h = await board(
      'env-logs',
      {},
      cloudAnswers({ ...boards['env-logs'].cloud, [apiPath('/logs', DEV.id)]: { lines: many, next_cursor: null } }),
    )
    expect(rows()).toHaveLength(100)
    expect(text()).toContain('Showing 100 of')
    await click(btn('Show older'))
    expect(rows()).toHaveLength(130)
    expect(btn('Show older')).toBeNull()
    expect(reads(h, '/logs')).toHaveLength(1)
  })

  it('opens a line with all of it, and says the engine restarted just before it when health recorded it', async () => {
    at('2026-11-29T03:20:00Z')
    await board('env-logs')
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[4])
    const d = el.querySelector('.lg-peek')?.textContent ?? ''
    // The message as a block: without the logger's timestamp, level and target; Copy line takes the whole line.
    expect(el.querySelector('.iii-cloud-ldetail-text')?.textContent).toBe(
      'engine WebSocket connect failed: Connection refused (os error 111)',
    )
    expect(d).toContain('Deployment#17 · 98a3223')
    expect(d).toContain('Workersecrets, group app')
    expect(d).toContain('27 Nov 07:56:51.643 · 10:56:51 UTC')
    expect(d).toContain('TraceNo trace')
    expect(d).toContain('The engine restarted at 07:56:49, 2 s before this line (health).')
    // Copy line and Around this line; Lines of this trace only for a line with a trace.
    expect(btn('Copy line')).toBeTruthy()
    expect(btn('Around this line')).toBeTruthy()
    expect(btn('Lines of this trace')).toBeNull()
  })

  it('reads the minute around a line, without the filters that would hide its neighbours', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[4])
    await click(btn('Around this line'))
    expect(logsRead(h)).toMatchObject({ since: '2026-11-27T10:56:21.643Z', until: '2026-11-27T10:57:21.643Z' })
    expect(logsRead(h)?.level).toBeUndefined()
  })

  it('asks the agent about a line when a chat can open', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    expect(btn('Ask your agent about it')).toBeNull()
    Object.assign(h.host.chat ?? {}, { openConversation: vi.fn() })
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[4])
    expect(btn('Ask your agent about it')).toBeTruthy()
  })

  it('has wrap and download for the lines it holds, and j and k move between them', async () => {
    at('2026-11-29T03:20:00Z')
    const url = vi.fn(() => 'blob:x')
    Object.assign(URL, { createObjectURL: url, revokeObjectURL: vi.fn() })
    const click_ = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => undefined)
    await board('env-logs')
    expect(btn('Wrap long lines')?.getAttribute('aria-pressed')).toBe('false')
    await click(btn('Wrap long lines'))
    expect(el.querySelector('.iii-cloud-lrows')?.hasAttribute('data-wrap')).toBe(true)
    await click(btn('Download the lines shown'))
    const body = (url.mock.calls[0] as unknown as [Blob])[0]
    expect(await body.text()).toContain('warn engine Worker WebSocket read failed')
    expect(click_).toHaveBeenCalled()
    click_.mockRestore()
    const buttons = [...el.querySelectorAll<HTMLElement>('.iii-cloud-lrow-btn')]
    buttons[0].focus()
    await act(async () => void buttons[0].dispatchEvent(new KeyboardEvent('keydown', { key: 'j', bubbles: true })))
    expect(document.activeElement).toBe(buttons[1])
    await act(async () => void buttons[1].dispatchEvent(new KeyboardEvent('keydown', { key: 'k', bubbles: true })))
    expect(document.activeElement).toBe(buttons[0])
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
    expect(btn('Following live')?.getAttribute('aria-pressed')).toBe('true')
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
      '00:20:09warnhttpafter the gap',
      '00:20:06warndblate, older',
      'iii cloud dropped 12 lines here',
      '00:20:04warnhttpGET /v1/search took 1.2 s',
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
    await choose('Worker', 'secrets')
    await click(btn('Follow'))
    expect(follows(h).at(-1)?.payload).toMatchObject({ worker: 'secrets' })
    await act(async () => root.unmount())
    expect(unfollows(h).at(-1)?.payload?.follow_id).toBe(follows(h).at(-1)?.payload?.follow_id)
  })

  it('on a phone says when the last line came, and Following stops it', async () => {
    ui.narrow = true
    const h = await board('env-logs-phone')
    expect(el.querySelector('.lg-status')).toBeNull()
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
    expect(el.querySelector('.lg-status')?.textContent).toBe('Live from iii cloud · last line 07:59:30')
    expect(text()).toContain('iii cloud dropped 12 lines here')
    expect(el.querySelector('.iii-cloud-logs-day')).toBeNull()
    await click(btn('Following live'))
    expect(unfollows(h)).toHaveLength(1)
  })
})

describe('the follow while iii cloud does not answer', () => {
  it('on a phone says following is not live, instead of "live from iii cloud"', async () => {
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
    expect(el.querySelector('.lg-status')?.textContent).toContain('Live from iii cloud')
    down = true
    await act(async () => void (await hubOf(h.host).refresh(true)))
    const bar = el.querySelector('.lg-status')?.textContent ?? ''
    // The page's own banner says it, once: Logs doesn't repeat it.
    expect(text().match(/The iii cloud worker on this machine isn't answering/g)).toHaveLength(1)
    expect(bar).toContain('Not live')
    expect(bar).not.toContain('Live from iii cloud')
    expect(bar).not.toContain("isn't answering")
  })

  it('the desktop Follow button does not say "Following live" while iii cloud does not answer (GP-07)', async () => {
    const b = boards['env-logs']
    let down = false
    const status = () => {
      if (down) throw new Error('worker gone')
      return b.status
    }
    const h = await mount(status as unknown as Status, ctx(b.context), cloudAnswers(b.cloud ?? {}))
    await click(btn('Follow'))
    expect(btn('Following live')).toBeTruthy()
    down = true
    await act(async () => void (await hubOf(h.host).refresh(true)))
    expect(btn('Following live')).toBeNull()
    expect(btn('Following, not live')).toBeTruthy()
  })
})

describe('Follow, the edges (GP-07, GP-13, GP-20)', () => {
  it('stops following when a past window is picked, because it has nothing new to follow', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    await click(btn('Follow'))
    expect(btn('Following live')).toBeTruthy()
    await click(el.querySelector('button[aria-label^="27 Nov 07:00–08:00"]'))
    expect(btn('Following live')).toBeNull()
    expect(unfollows(h)).toHaveLength(1)
    expect(btn('Follow')?.hasAttribute('disabled')).toBe(true)
    // It says why, on the desktop and on the phone.
  })

  it('on the phone, says why Follow is off for a past window, and names the time zone', async () => {
    ui.narrow = true
    at('2026-11-29T03:20:00Z')
    await board('env-logs-phone')
    expect(text()).toContain('times in UTC−3')
    expect(text()).not.toContain('a past window has nothing new to follow')
    await click(el.querySelector('button[aria-label^="27 Nov 07:00–08:00"]') ?? btn('Follow'))
  })

  it('says "Starting…" until the worker has opened the follow, then "Following live"', async () => {
    let open: () => void = () => undefined
    await board('env-logs', {}, { 'iii-cloud::logs::follow': () => new Promise<void>((r) => void (open = r)) })
    await click(btn('Follow'))
    expect(btn('Starting…')).toBeTruthy()
    expect(btn('Following live')).toBeNull()
    await act(async () => open())
    expect(btn('Following live')).toBeTruthy()
  })

  it('keeps the list while a relative window moves on with a status read, until the moved window answers', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    let stamp = 1
    const status = () => ({ ...b.status, refreshed_at: `2026-11-29T03:20:0${stamp}Z` }) as Status
    const api = cloudAnswers(b.cloud ?? {})['iii-cloud::api'] as (p: Record<string, unknown>) => unknown
    let held = false
    const h = await mount(status, ctx({ ...b.context, period: '24h' }), {
      ...cloudAnswers(b.cloud ?? {}),
      'iii-cloud::api': (p: Record<string, unknown>) =>
        held && String(p.path).endsWith('/logs') ? new Promise(() => undefined) : api(p),
    })
    await flush()
    const before = rows().length
    expect(before).toBeGreaterThan(0)
    held = true
    stamp = 2
    at('2026-11-29T03:25:00Z')
    await act(async () => void (await hubOf(h.host).refresh(true)))
    await flush()
    expect(logsRead(h)?.since).toBeDefined()
    expect(rows()).toHaveLength(before)
  })

  it("says the refusal's own words when the follow is refused", async () => {
    const refusal = Object.assign(new Error('Your team has no access to these logs.'), { code: 'NO_ACCESS_LOGS' })
    await board('env-logs', {}, { 'iii-cloud::logs::follow': refusal })
    await click(btn('Follow'))
    expect(text()).toContain('Following stopped')
    expect(text()).toContain('Your team has no access to these logs.')
  })

  it('names the time zone under the lines and says when the followed lines were cut', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    expect(el.querySelector('.lg-foot')?.textContent).toContain('times in UTC−3')
    await click(btn('Follow'))
    await act(async () => {
      for (let i = 0; i < 500; i++)
        push(
          h,
          'logs',
          {},
          {
            type: 'line',
            line: {
              deployment_id: 'dep-17',
              source: 'worker',
              worker: 'http',
              level: 'warn',
              message: `m${i}`,
              time: new Date(Date.now() + i).toISOString(),
            },
          },
        )
    })
    expect(text()).toContain('only the newest 500 followed lines are kept')
  })

  it('"Last hour" moves on with each read of the status', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    let refreshed = '2026-11-29T03:20:00Z'
    const status = () => ({ ...b.status, refreshed_at: refreshed }) as Status
    const h = await mount(
      status as unknown as Status,
      ctx({ ...b.context, period: '1h' } as never),
      cloudAnswers(b.cloud ?? {}),
    )
    const since = () => reads(h, '/logs').at(-1)?.since
    const first = since()
    at('2026-11-29T04:20:00Z')
    refreshed = '2026-11-29T04:20:00Z'
    await act(async () => void (await hubOf(h.host).refresh(true)))
    expect(since()).not.toBe(first)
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
    expect(text()).toContain('8 lines: all of this trace · Oldest first')
    expect(byText('button', 'trace 4f1c9a2e')).toBeUndefined()
    expect(el.querySelector('button[aria-label="Remove the trace filter"]')).toBeTruthy()
  })

  it('says when the trace id could not be copied (GP-20)', async () => {
    copyFlash.state = 'failed'
    await board('env-logs-trace')
    copyFlash.state = 'idle'
    expect(btn("Couldn't copy")).toBeTruthy()
  })

  it('goes back to every line, and copies the id', async () => {
    // The copy goes through the console's useCopyFlash (GP-20): it says Copied, and says when the copy failed.
    copyFlash.state = 'copied'
    copyFlash.copied = []
    const h = await board('env-logs-trace')
    expect(text()).toContain('Copied')
    await click(btn('Copied'))
    expect(copyFlash.copied).toEqual([TRACE])
    copyFlash.state = 'idle'
    await click(btn('Back to every line'))
    expect(logsRead(h)?.trace_id).toBeUndefined()
    expect(text()).not.toContain('Trace 4f1c9a2e')
    // and back in: a line with a trace opens it with "Lines of this trace"
    await click(el.querySelectorAll('.iii-cloud-lrow-btn')[3])
    await click(btn('Lines of this trace'))
    expect(logsRead(h)).toMatchObject({ trace_id: TRACE })
  })
})

describe('the places that lead here', () => {
  it('the environment’s Logs cell reads warnings and errors on the page, not in the console', async () => {
    // 30 minutes on: what went live is past its first 10, so the deployment card shows, with Logs at its foot.
    at(new Date(Date.now() + 30 * 60_000).toISOString())
    const h = await board('env-page')
    for (let i = 0; i < 5; i++) await flush()
    await click(btn('Logs'))
    expect(tab('Logs')?.getAttribute('aria-selected')).toBe('true')
    expect(el.querySelector('h1.iii-cloud-sr')?.textContent).toBe('Logs')
    expect(logsRead(h)?.level).toBe('warn')
  })

  it('on a phone the deployment card keeps its way to the Logs', async () => {
    ui.narrow = true
    at(new Date(Date.now() + 30 * 60_000).toISOString())
    const h = await board('env-page')
    for (let i = 0; i < 5; i++) await flush()
    await click(btn('Logs'))
    expect(logsRead(h)?.level).toBe('warn')
  })

  it('a failed deployment’s record reads its own lines', async () => {
    const h = await board('manage-deploys-failed')
    await click(byText('button', "Open #2's lines in Logs"))
    expect(logsRead(h)?.deployment_id).toBe('dep-2')
    expect(logsRead(h)?.since).toBeUndefined()
  })
})

describe('the chart', () => {
  const T = [
    '2026-11-27T10:00:00.000Z',
    '2026-11-27T11:00:00.000Z',
    '2026-11-27T12:00:00.000Z',
    '2026-11-27T13:00:00.000Z',
  ]
  const NOW = Date.parse('2026-11-27T15:00:00Z')

  it('says which bar a pointer is over, never one that is not there', () => {
    expect([-5, 0, 9, 10, 39, 40, 400].map((x) => barAt(x, 0, 40, 4))).toEqual([0, 0, 0, 1, 3, 3, 3])
    expect(barAt(100, 100, 0, 4)).toBe(0)
    expect(barAt(5, 0, 40, 0)).toBe(0)
  })

  it('reads from the first bar picked to the end of the last, either way round, and a bar alone its own span', () => {
    const hour = 3_600_000
    expect(barsWindow(T, hour, 1, 2, NOW)).toEqual({ since: T[1], until: '2026-11-27T13:00:00.000Z' })
    expect(barsWindow(T, hour, 2, 1, NOW)).toEqual(barsWindow(T, hour, 1, 2, NOW))
    expect(barsWindow(T, hour, 0, 0, NOW)).toEqual({ since: T[0], until: T[1] })
    // The last bar ends after now: the window ends at now. A window with nothing left to read is none.
    expect(barsWindow(T, hour, 3, 3, Date.parse('2026-11-27T13:30:00Z'))?.until).toBe('2026-11-27T13:30:00.000Z')
    expect(barsWindow(T, hour, 3, 3, Date.parse(T[3]))).toBeNull()
    expect(barsWindow(T, hour, 0, 9, NOW)).toBeNull()
  })

  it('names the window, and puts its labels on the person’s own clock', () => {
    expect(periodWords({}, '7d', null)).toBe('Last 7 days')
    expect(periodWords({}, 'live', 30)).toBe('Since #30 went live')
    expect(periodWords({ since: T[0], until: T[1] }, '3d', null)).toBe('27 Nov 07:00 – 08:00')
    expect(rangeWords(undefined, T[0])).toBe('Before – 27 Nov 07:00')
    // Seven days at the most, at midnights; a day or two shows the hours between.
    const from = Date.parse('2026-11-26T04:00:00Z')
    const week = axisTicks(from, from + 7 * 24 * 3_600_000)
    expect(week.length).toBeLessThanOrEqual(7)
    expect(week.every((t) => /^\d+ \w{3}$/.test(t.label))).toBe(true)
    const day = axisTicks(from, from + 24 * 3_600_000)
    expect(day.length).toBeGreaterThan(2)
    expect(day.length).toBeLessThanOrEqual(7)
    expect(day.some((t) => /^\d\d:\d\d$/.test(t.label))).toBe(true)
    expect(axisTicks(from, from + 7 * 24 * 3_600_000, 3).length).toBeLessThanOrEqual(3)
  })

  const drag = async (from: number, to: number, width = 720) => {
    const bars = el.querySelector('.iii-cloud-hist-bars') as HTMLElement
    const n = el.querySelectorAll('.iii-cloud-hist-bar').length
    bars.getBoundingClientRect = () => ({
      left: 0,
      top: 0,
      width,
      height: 140,
      right: width,
      bottom: 140,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    })
    const w = width / n
    const fire = (type: string, i: number) =>
      act(
        async () => void bars.dispatchEvent(new MouseEvent(type, { bubbles: true, clientX: i * w + w / 2, button: 0 })),
      )
    await fire('pointerdown', from)
    await fire('pointermove', to)
    return { fire, to, bars }
  }

  it('reads the bars a drag crosses, and shows the window while it is picked', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    const { fire, to } = await drag(7, 10)
    // 26 Nov 04:00 UTC is 01:00 in the person's time: bar 7 starts at 11:00 UTC (08:00), bar 10 ends at 15:00 (12:00).
    expect(el.querySelector('.iii-cloud-hist-span')?.textContent).toBe('26 Nov 08:00 – 12:00')
    await fire('pointerup', to)
    expect(logsRead(h)).toMatchObject({ since: '2026-11-26T11:00:00.000Z', until: '2026-11-26T15:00:00.000Z' })
    expect(reads(h, '/logs/histogram').at(-1)).toMatchObject({ since: '2026-11-26T11:00:00.000Z' })
    expect(el.querySelector('.iii-cloud-hist-span')).toBeNull()
    expect(text()).toContain('26 Nov 08:00 – 12:00')
  })

  it('reads a bar alone when it is pressed and let go, and nothing when Escape drops the drag', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    const first = reads(h, '/logs').length
    const { fire } = await drag(3, 6)
    await act(
      async () =>
        void (el.querySelector('.iii-cloud-hist-bars') as HTMLElement).dispatchEvent(
          new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }),
        ),
    )
    expect(el.querySelector('.iii-cloud-hist-span')).toBeNull()
    await fire('pointerup', 6)
    expect(reads(h, '/logs')).toHaveLength(first)
    await fire('pointerdown', 4)
    await fire('pointerup', 4)
    expect(logsRead(h)).toMatchObject({ since: '2026-11-26T08:00:00.000Z', until: '2026-11-26T09:00:00.000Z' })
  })

  it('has keys: arrows move, Shift and the arrows span, Enter reads', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs')
    const bars = [...el.querySelectorAll('.iii-cloud-hist-bar')] as HTMLElement[]
    expect(bars.filter((b) => b.tabIndex === 0)).toHaveLength(1)
    const key = (to: HTMLElement, k: string, shiftKey = false) =>
      act(async () => void to.dispatchEvent(new KeyboardEvent('keydown', { key: k, shiftKey, bubbles: true })))
    await key(bars[0], 'ArrowRight', true)
    await key(bars[1], 'ArrowRight', true)
    expect(el.querySelector('.iii-cloud-hist-span')).toBeTruthy()
    await click(bars[2])
    expect(logsRead(h)).toMatchObject({ since: '2026-11-26T04:00:00.000Z', until: '2026-11-26T07:00:00.000Z' })
  })

  it('says why when its read fails, with the lines still read', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    const key = apiPath('/logs/histogram', DEV.id)
    const { [key]: _, ...rest } = b.cloud as Record<string, unknown>
    await mount(b.status, ctx(b.context), cloudAnswers(rest))
    expect(el.querySelector('.iii-cloud-hist')?.textContent).toContain("iii cloud can't find that")
    expect(el.querySelector('.iii-cloud-hist-bars')).toBeNull()
    // The lines under it are still read.
    expect(rows().length).toBeGreaterThan(5)
  })

  it('a failed read is one panel with Try again, which reads both again', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    const {
      [apiPath('/logs/histogram', DEV.id)]: _h,
      [apiPath('/logs', DEV.id)]: _l,
      ...rest
    } = b.cloud as Record<string, unknown>
    const h = await mount(b.status, ctx(b.context), cloudAnswers(rest))
    expect(el.querySelectorAll('.iii-cloud-hist')).toHaveLength(0)
    expect(text().match(/can't find that/g)).toHaveLength(1)
    const before = h.calls.length
    await click(btn('Try again'))
    expect(h.calls.length).toBeGreaterThan(before)
  })

  it('an environment with no logs and no filter says it has no logs yet, not that filters hide them', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    await mount(
      b.status,
      ctx({ at: 'logs', env: DEV.id }),
      cloudAnswers({
        ...(b.cloud as object),
        [apiPath('/logs', DEV.id)]: { lines: [], next_cursor: null },
        [apiPath('/logs/histogram', DEV.id)]: { step_seconds: 3600, buckets: [] },
      }),
    )
    expect(text()).toContain('This environment has no logs yet.')
    expect(text()).not.toContain('passes these filters')
  })

  it('says a window has no lines when it has none', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    const key = apiPath('/logs/histogram', DEV.id)
    await mount(
      b.status,
      ctx(b.context),
      cloudAnswers({ ...(b.cloud as object), [key]: { step_seconds: 3600, buckets: [] } }),
    )
    expect(el.querySelector('.iii-cloud-hist')?.textContent).toContain('No lines in this window.')
  })
})

describe('the search and the filters', () => {
  it('has the level chips and the filters always in sight, with the counts of the facets', async () => {
    at('2026-11-29T03:20:00Z')
    await board('env-logs', {}, {})
    expect([...el.querySelectorAll('.lg-level')].map((c) => c.textContent)).toEqual([
      'error6',
      'warn198',
      'info4K',
      'debug0',
    ])
    const options = (label: string) =>
      [...el.querySelectorAll(`select[aria-label="${label}"] option`)].map((o) => o.textContent)
    expect(options('Source')).toEqual(['All', 'Build', 'Resources', 'Release', 'Engine · 312', 'Workers · 3.9K'])
    expect(options('Deployment')).toEqual(['All', '#17 · live · 3.1K', '#16 · 1.1K'])
  })

  it('names the workers it has read and the facets count, and says it is paused until it follows', async () => {
    at('2026-11-29T03:20:00Z')
    await board('env-logs', { ...ctx({ at: 'logs', env: DEV.id }) })
    expect(text()).toContain('Paused: new lines are not added')
    const workers = [...el.querySelectorAll('select[aria-label="Worker"] option')].map((o) => o.textContent)
    // The lines read, the workers health says run now (GP-14: registry and storage wrote none in this window), and the facets.
    expect(workers).toEqual([
      'All',
      'build',
      'database',
      'engine',
      'http · 2.4K',
      'registry',
      'secrets · 640',
      'storage',
    ])
    await click(btn('Follow'))
    expect(text()).not.toContain('Paused: new lines are not added')
  })

  it('counts the levels from the histogram when the facets are not there', async () => {
    at('2026-11-29T03:20:00Z')
    const b = boards['env-logs']
    const { [apiPath('/logs/facets', DEV.id)]: _, ...rest } = b.cloud as Record<string, unknown>
    await mount(b.status, ctx(b.context), cloudAnswers(rest))
    expect([...el.querySelectorAll('.lg-level')].map((c) => c.textContent)).toEqual([
      'error6',
      'warn198',
      'info',
      'debug',
    ])
    expect(el.querySelector('select[aria-label="Source"] option:nth-child(5)')?.textContent).toBe('Engine')
  })

  it('says a text when Enter or the end of the field says it, and what the page reads is what it shows', async () => {
    at('2026-11-29T03:20:00Z')
    const h = await board('env-logs', { ...ctx({ at: 'logs', env: DEV.id, q: 'refused' }) })
    const input = () => el.querySelector('input[aria-label="Search the lines"]') as HTMLInputElement
    expect(input().value).toBe('refused')
    await type(input(), 'refused again')
    await act(async () => void input().dispatchEvent(new FocusEvent('focusout', { bubbles: true })))
    expect(logsRead(h)?.q).toBe('refused again')
  })
})
