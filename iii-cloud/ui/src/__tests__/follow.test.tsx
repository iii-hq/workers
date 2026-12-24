// Pushed, never polled: the status, the deployment's events and the machines stream reach the page as the worker's
// `on-stream` / `on-log` calls, which the page observes. Each test fires those events by hand.
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { CloudPage } from '../CloudPage'
import { type Board, boards } from '../fixtures'
import { apiPath } from '../fixtures/base'
import { DEV as RUNNING_DEV } from '../fixtures/deploy'
import { DEV } from '../fixtures/deploys'
import { WATCHING_AT } from '../fixtures/overview'
import { follow } from '../follow'
import { hubOf } from '../hub'
import { fakeHost, push } from './host'
import { board, cloudAnswers, ctx, el, flush, pushEvent, root, text, usePage } from './util'

usePage()
afterEach(() => vi.useRealTimers())

type Asked = Record<string, unknown>
const healthReads = (h: { calls: { id: string; payload?: Record<string, unknown> }[] }, env: string) =>
  h.calls.filter((c) => c.id === 'iii-cloud::api' && c.payload?.path === apiPath('/health', env)).length
const wait = (ms: number) => act(async () => void (await new Promise((r) => setTimeout(r, ms))))

describe('follow', () => {
  it('listens for its own follow_id before it asks, and closes both ends', () => {
    const h = fakeHost({} as never)
    const seen: unknown[] = []
    const close = follow(h.host, { fn: 'stream', kind: 'machines', environment_id: 'e1' }, (e) => seen.push(e))
    const asked = h.calls.find((c) => c.id === 'iii-cloud::stream::follow')?.payload
    expect(asked).toMatchObject({ kind: 'machines', environment_id: 'e1' })
    const id = String(asked?.follow_id)
    expect(h.observed[0].source).toEqual({
      function_id: 'iii-cloud::on-stream',
      filters: { 'input.follow_id': { $eq: id } },
    })
    push(h, 'stream', { kind: 'machines' }, { type: 'event', event: { type: 'snapshot' } })
    expect(seen).toHaveLength(1)
    close()
    expect(h.calls.at(-1)).toEqual({ id: 'iii-cloud::stream::unfollow', payload: { follow_id: id } })
    expect(h.handlers.size).toBe(0)
  })

  it('lets nobody observe what it gets', () => {
    const h = fakeHost({} as never)
    follow(h.host, { fn: 'logs', environment_id: 'e1' }, () => undefined)
    expect(h.host.iii.on).toHaveBeenCalledWith(expect.stringMatching(/^iii::iii-cloud-ui::logs::/), expect.anything(), {
      observable: false,
    })
  })

  it('a refused follow is an end the page can read, not an error', async () => {
    const h = fakeHost({} as never, { 'iii-cloud::logs::follow': new Error('NOT_CONNECTED') })
    const seen: { type: string; reason?: string }[] = []
    follow(h.host, { fn: 'logs', environment_id: 'e1' }, (e) => seen.push(e as never))
    await flush()
    expect(seen).toMatchObject([{ type: 'end', reason: 'refused' }])
  })
})

describe('the status', () => {
  it('has no timer: it reads again when the tab is visible again or focused, and not before', async () => {
    const h = await board('deploy-what')
    const reads = () => h.calls.filter((c) => c.id === 'iii-cloud::status').length
    const first = reads()
    await wait(100)
    expect(reads()).toBe(first)
    await act(async () => void window.dispatchEvent(new Event('focus')))
    expect(reads()).toBe(first + 1)
    await act(async () => void document.dispatchEvent(new Event('visibilitychange')))
    expect(reads()).toBe(first + 2)
    expect(hubOf(h.host)).toBeTruthy()
  })

  it('Projects has no event of a deployment made elsewhere: on screen it is read each minute (D-203)', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    const b: Board = boards.home
    let at = '2026-07-29T14:40:00'
    const h = fakeHost(() => ({ ...b.status, refreshed_at: at }), cloudAnswers(b.cloud ?? {}))
    const show = (visible: boolean, context: unknown = { at: 'start' }, id = 1) =>
      act(async () =>
        root.render(<CloudPage host={h.host} panelSide="right" tabId="t" visible={visible} {...ctx(context, id)} />),
      )
    const reads = () => h.calls.filter((c) => c.id === 'iii-cloud::status').length
    const minute = async () => {
      const before = reads()
      await act(async () => void vi.advanceTimersByTime(60_000))
      await flush()
      return reads() - before
    }
    await show(true)
    await flush()
    const asOf = () => el.querySelector('.cl-tabs')?.textContent
    expect(asOf()).toMatch(/as of .*14:40/)
    at = '2026-07-29T14:41:00'
    expect(await minute()).toBe(1)
    expect(asOf()).toMatch(/as of .*14:41/)
    // Behind another pane or another window nothing is read, and coming back reads it.
    await show(false)
    expect(await minute()).toBe(0)
    const before = reads()
    await show(true)
    expect(reads()).toBe(before + 1)
    const seen = vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
    expect(await minute()).toBe(0)
    seen.mockRestore()
    // So is an environment's page: "as of 10:50" does not stay there at 11:04.
    await show(true, { at: 'env', env: '' }, 2)
    await flush()
    expect(await minute()).toBe(1)
  })

  it('on screen, a commit made in the folder shows in seconds, with no read of iii cloud (D-203)', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
    const b: Board = boards['manage-overview']
    const project = b.status.project!
    type Folder = { path: string; environment_id: string | null; checkout: typeof project.checkout }
    const none: Folder['checkout'] = { ...project.checkout, not_served: [], unsent: [] }
    const mine = { sha: 'c0ffee1'.padEnd(40, '0'), message: 'Teach the menu a new dish' }
    let now: Folder = { path: project.path, environment_id: project.environment!.id, checkout: none }
    const h = fakeHost(
      { ...b.status, project: { ...project, checkout: none } },
      { ...cloudAnswers(b.cloud ?? {}), 'iii-cloud::project::checkout': () => now },
    )
    const page = (visible: boolean) => (
      <CloudPage host={h.host} panelSide="right" tabId="t" visible={visible} {...ctx({ at: 'env', env: '' })} />
    )
    const count = (id: string) => h.calls.filter((c) => c.id === id).length
    const seconds = async (n: number) => {
      await act(async () => void vi.advanceTimersByTime(n * 1000))
      await flush()
    }
    await act(async () => root.render(page(true)))
    await flush()
    await seconds(5)
    expect(count('iii-cloud::project::checkout')).toBe(1)
    expect(text()).not.toContain(mine.message)
    const whole = count('iii-cloud::status')
    now = { ...now, checkout: { ...none, not_served: [mine], unsent: [mine] } }
    await seconds(5)
    expect(text()).toContain(mine.message)
    expect(count('iii-cloud::status')).toBe(whole)
    // Of another folder it says nothing here, and out of sight nothing is asked.
    now = { path: '/elsewhere', environment_id: null, checkout: none }
    await seconds(5)
    expect(text()).toContain(mine.message)
    await act(async () => root.render(page(false)))
    const asked = count('iii-cloud::project::checkout')
    await seconds(30)
    expect(count('iii-cloud::project::checkout')).toBe(asked)
  })
})

describe('a deployment on screen', () => {
  it('follows its events and machines: the lines come as they happen, the health is read once and again at a stage, a machines snapshot or the end', async () => {
    const h = await board('deploy-follow-running')
    expect(h.calls.filter((c) => c.id === 'iii-cloud::stream::follow').map((c) => c.payload)).toMatchObject([
      { kind: 'deployment', deployment_id: 'dep-6', environment_id: RUNNING_DEV.id },
      { kind: 'machines', environment_id: RUNNING_DEV.id },
    ])
    expect(text()).toContain('applying migration 0008_trgm.sql · done')
    expect(text()).not.toContain('replaying the dump')
    await pushEvent(
      h,
      { kind: 'deployment' },
      { type: 'log', at: new Date().toISOString(), log: { worker: 'api', message: 'replaying the dump' } },
    )
    expect(text()).toContain('replaying the dump')
    // The bursts of a replay and a stage that follows are one read, 300 ms after the last.
    const before = healthReads(h, RUNNING_DEV.id)
    await pushEvent(
      h,
      { kind: 'deployment' },
      { type: 'stage', at: 'x', stage: { name: 'workers', status: 'running' } },
    )
    await pushEvent(h, { kind: 'deployment' }, { type: 'status', at: 'x', status: 'in_progress' })
    expect(healthReads(h, RUNNING_DEV.id)).toBe(before)
    await wait(400)
    expect(healthReads(h, RUNNING_DEV.id)).toBe(before + 1)
    // Nothing else reads it: no timer.
    await wait(400)
    expect(healthReads(h, RUNNING_DEV.id)).toBe(before + 1)
    // The workers came up after the last event: iii cloud's machines snapshot reads it again.
    await pushEvent(h, { kind: 'machines' }, { type: 'snapshot', at: 'x', machines: { groups: [] } })
    await wait(400)
    expect(healthReads(h, RUNNING_DEV.id)).toBe(before + 2)
  })

  it('leaving the screen closes the follow', async () => {
    const h = await board('deploy-follow-running')
    const ids = h.calls
      .filter((c) => c.id === 'iii-cloud::stream::follow')
      .map((c) => ({ follow_id: c.payload?.follow_id }))
    await act(async () => el.parentElement?.replaceChildren())
    await act(async () => (await import('./util')).root.render(null))
    expect(h.calls.filter((c) => c.id === 'iii-cloud::stream::unfollow').map((c) => c.payload)).toEqual(ids)
  })
})

describe('the watch window', () => {
  it('says that the workers were not read until iii cloud has looked at them, and never "0 of 0 up" (D-205)', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] })
    vi.setSystemTime(WATCHING_AT)
    const at = new Date(WATCHING_AT).toISOString()
    let health: object = { status: 'down', checked_at: '2026-01-01T00:00:00Z', engine: 'down', workers: [], events: [] }
    const cloud = cloudAnswers(boards['next-watching'].cloud ?? {})['iii-cloud::api'] as (p: Asked) => unknown
    const api = (p: Asked) => (p.path === apiPath('/health', DEV.id) ? { status: 200, body: health } : cloud(p))
    const h = await board('next-watching', {}, { 'iii-cloud::api': api })
    for (let i = 0; i < 5; i++) await flush()
    expect(text()).toContain('Not read')
    expect(text()).not.toContain('0 of 0 up')
    const tick = () => act(async () => void vi.advanceTimersByTime(5000))
    health = {
      ...health,
      status: 'healthy',
      checked_at: at,
      engine: 'ready',
      workers: [{ worker: 'web', ready: true }],
    }
    await tick()
    for (let i = 0; i < 5; i++) await flush()
    expect(text()).toContain('1 of 1 up')
    const read = healthReads(h, DEV.id)
    await tick()
    await flush()
    expect(healthReads(h, DEV.id)).toBe(read)
  })

  it('follows the machines while it is open: a snapshot replaces what was read and has the health read again', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(WATCHING_AT)
    const h = await board('next-watching')
    for (let i = 0; i < 5; i++) await flush()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::stream::follow').map((c) => c.payload)).toMatchObject([
      { kind: 'machines', environment_id: DEV.id },
    ])
    // The machines show in the Workers panel's group card, which the stream keeps current.
    const api = () => el.querySelector('[aria-label="Workers"] [aria-label="Group api"]')?.textContent ?? ''
    expect(api()).toContain('2 machines · ')
    const before = healthReads(h, DEV.id)
    const group = (name: string, current: number) => ({
      name,
      workers: ['w'],
      current_workers: ['w'],
      effective_size: '1x',
      size: '1x',
      replicas: { min: 1, max: 4, current },
    })
    await pushEvent(
      h,
      { kind: 'machines' },
      {
        type: 'snapshot',
        at: 'x',
        machines: { groups: [group('api', 5)] },
      },
    )
    expect(api()).toContain('5 machines · 1x')
    await wait(400)
    expect(healthReads(h, DEV.id)).toBe(before + 1)
    // A scale step is no snapshot: nothing new to read.
    await pushEvent(
      h,
      { kind: 'machines' },
      { type: 'scale', at: 'x', scale: { at: 'x', group: 'api', from: 5, to: 6 } },
    )
    await wait(400)
    expect(healthReads(h, DEV.id)).toBe(before + 1)
  })

  it('after the 10 minutes it follows nothing', async () => {
    vi.useFakeTimers({ toFake: ['Date'] })
    vi.setSystemTime(WATCHING_AT + 5 * 60_000)
    const h = await board('next-watching')
    for (let i = 0; i < 5; i++) await flush()
    expect(h.calls.filter((c) => c.id === 'iii-cloud::stream::follow')).toEqual([])
  })
})
