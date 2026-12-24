// Pushed, never polled: the status, the deployment's events and the machines stream reach the page as the worker's
// `on-stream` / `on-log` calls, which the page observes. Each test fires those events by hand.
import { act } from 'react'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { boards } from '../fixtures'
import { apiPath } from '../fixtures/base'
import { DEV as RUNNING_DEV } from '../fixtures/deploy'
import { DEV } from '../fixtures/deploys'
import { WATCHING_AT } from '../fixtures/overview'
import { follow } from '../follow'
import { hubOf } from '../hub'
import { fakeHost, push } from './host'
import { board, cloudAnswers, el, flush, pushEvent, text, usePage } from './util'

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
