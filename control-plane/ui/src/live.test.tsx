// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { BriefingScope } from './company'
import { useLiveState, useMachine, useWork, QUIET_MS } from './live'
import { useSummary } from './live-company'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const mounted: Array<() => void> = []

function render<P, T>(use: (props: P) => T, props: P) {
  const root = createRoot(document.createElement('div'))
  let latest: T
  function Probe({ value }: { value: P }) {
    latest = use(value)
    return null
  }
  const show = (value: P) => act(async () => root.render(<Probe value={value} />))
  const unmount = () => act(() => root.unmount())
  mounted.push(unmount)
  return { show, unmount, ready: show(props), get now() { return latest } }
}

function engine() {
  const handlers = new Map<string, () => void>()
  const listeners: Array<(s: string) => void> = []
  const answer = vi.fn(async (id: string, payload?: Record<string, unknown>): Promise<unknown> => {
    if (id === 'control-plane::summary::get') return { window: payload?.window, machine: {}, projects: [] }
    if (id === 'control-plane::status') return { state: 'ready' }
    return { activities: [], items: [], projects: [], machine: null, status: 'ready' }
  })
  const host = {
    iii: {
      browserId: 'tab',
      call: answer,
      on: (id: string, handler: () => void) => {
        handlers.set(id, handler)
        return () => {}
      },
      observe: () => () => {},
      addConnectionStateListener: (listener: (s: string) => void) => {
        listeners.push(listener)
        listener('connected')
        return () => {}
      },
    },
  } as unknown as Host
  return {
    host,
    answer,
    reads: (id: string) => answer.mock.calls.filter(([called]) => called === id).length,
    sample: () => act(async () => handlers.get('iii::control-plane-ui::resources')?.()),
    connection: (s: string) => act(async () => listeners.forEach((l) => void l(s))),
  }
}

const wait = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)))

beforeEach(() => vi.useFakeTimers())
afterEach(() => {
  for (const unmount of mounted.splice(0)) unmount()
  vi.useRealTimers()
})

describe('useLiveState (contract 5.8.3, A16)', () => {
  const page = (host: Host) => useLiveState(host, useWork(host), useMachine(host))

  it('is live only after something arrived, and says when', async () => {
    const { host, answer } = engine()
    const answers: Array<() => void> = []
    answer.mockImplementation(() => new Promise((resolve) => answers.push(() => resolve({ activities: [], state: 'ready' }))))
    const hook = render(page, host)
    await hook.ready
    expect(hook.now).toMatchObject({ state: 'reconnecting', at: null })
    await act(async () => answers.forEach((a) => void a()))
    expect(hook.now).toMatchObject({ state: 'live', at: Date.now() })
  })

  it('reads again by itself after three samples of silence, and not while samples come', async () => {
    const { host, reads, sample } = engine()
    const hook = render(page, host)
    await hook.ready
    for (let i = 0; i < 6; i++) {
      await wait(QUIET_MS / 3)
      await sample()
    }
    expect(reads('control-plane::status')).toBe(1)
    await wait(QUIET_MS)
    expect(reads('control-plane::status')).toBe(2)
    expect(hook.now.state).toBe('live')
  })

  it('says paused when that read fails or is never answered, and comes back alone', async () => {
    const { host, answer } = engine()
    const working = answer.getMockImplementation()
    const hook = render(page, host)
    await hook.ready
    answer.mockImplementation(() => new Promise(() => undefined))
    await wait(QUIET_MS)
    await wait(30_000)
    expect(hook.now.state).toBe('paused')
    answer.mockImplementation(working as never)
    await wait(QUIET_MS)
    expect(hook.now.state).toBe('live')
  })

  it('says reconnecting without a connection and reads again when it is back', async () => {
    const { host, reads, connection } = engine()
    const hook = render(page, host)
    await hook.ready
    await connection('reconnecting')
    expect(hook.now.state).toBe('reconnecting')
    await connection('connected')
    expect(hook.now.state).toBe('live')
    expect(reads('control-plane::status')).toBe(2)
  })
})

describe('a read of what needs the person that fails (D-227)', () => {
  it('leaves on the page what was there until one answers', async () => {
    const { host, answer } = engine()
    const working = answer.getMockImplementation() as (id: string) => Promise<unknown>
    const ask = { id: 'x', kind: 'question', activity_id: 'a' }
    const reading = (attention: () => Promise<unknown>) =>
      answer.mockImplementation(((id: string) => (id === 'control-plane::attention::list' ? attention() : working(id))) as never)
    reading(async () => ({ items: [ask], open_count: 1 }))
    const hook = render((h: Host) => useWork(h), host)
    await hook.ready
    expect(hook.now.data?.attention).toEqual([ask])
    reading(() => Promise.reject(new Error('no answer')))
    await act(async () => hook.now.refresh())
    expect(hook.now.data?.attention).toEqual([ask])
    reading(async () => ({ items: [], open_count: 0 }))
    await act(async () => hook.now.refresh())
    expect(hook.now.data?.attention).toEqual([])
  })
})

describe('a client that gave up', () => {
  it('is paused, and says that only the page can come back', async () => {
    const { host, connection } = engine()
    const hook = render((h: Host) => useLiveState(h, useWork(h), useMachine(h)), host)
    await hook.ready
    await connection('failed')
    expect(hook.now).toMatchObject({ state: 'paused', gaveUp: true })
    await connection('connected')
    expect(hook.now).toMatchObject({ state: 'live', gaveUp: false })
  })
})

describe('useSummary (A16)', () => {
  const use = (props: { host: Host; scope: BriefingScope }) => useSummary(props.host, props.scope)

  it('keeps the briefing when the list is mounted again', async () => {
    const { host, answer } = engine()
    const first = render(use, { host, scope: 'since_last_look' })
    await first.ready
    first.unmount()
    answer.mockImplementation(() => new Promise(() => undefined))
    const again = render(use, { host, scope: 'since_last_look' })
    await again.ready
    expect(again.now.loading).toBe(false)
    expect(again.now.data).toMatchObject({ window: 'since_last_look' })
  })

  it('asks for the other window at once and never shows one for the other', async () => {
    const { host } = engine()
    const hook = render(use, { host, scope: 'since_last_look' })
    await hook.ready
    await hook.show({ host, scope: 'today' })
    expect(hook.now.data?.window).not.toBe('since_last_look')
    await wait(1_000)
    expect(hook.now.data).toMatchObject({ window: 'today' })
  })
})
