// @vitest-environment jsdom
import { act, Profiler } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { rowActivity } from '@/lib/chat-row-activity'
import type { Conversation } from '@/types/chat'
import { RowTime } from './RowTime'

const NOW = 1_700_000_000_000
const MIN = 60_000

const working = (since: number | undefined): Conversation => ({
  id: 'c',
  title: 'Port the parser',
  model: null,
  messages: [],
  createdAt: NOW - 60 * MIN,
  updatedAt: NOW - 5 * MIN,
  status: 'working',
  statusSince: { status: 'working', since, reasonSince: NOW },
})

let root: Root
let host: HTMLElement
/** Counts renders of whatever stands around the label. */
const rowRenders = vi.fn()

function Row({ conversation }: { conversation: Conversation }) {
  rowRenders()
  return (
    <RowTime activity={rowActivity(conversation)} conversation={conversation} />
  )
}

beforeEach(() => {
  vi.useFakeTimers({ now: NOW })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  rowRenders.mockClear()
  host = document.createElement('div')
  root = createRoot(host)
})

afterEach(() => {
  act(() => root.unmount())
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const pass = (ms: number) => act(() => vi.advanceTimersByTime(ms))

describe('RowTime', () => {
  it('ticks the minutes without drawing the row again', () => {
    const commits = vi.fn()
    act(() =>
      root.render(
        <Profiler id="list" onRender={commits}>
          <Row conversation={working(NOW)} />
        </Profiler>,
      ),
    )
    expect(host.textContent).toBe('Working')
    commits.mockClear()

    // Within a minute the timer runs and nothing at all is drawn.
    pass(50_000)
    expect(commits).not.toHaveBeenCalled()

    pass(15_000)
    expect(host.textContent).toBe('Working 1m')
    pass(MIN)
    pass(MIN)
    expect(host.textContent).toBe('Working 3m')
    // One small commit per minute, none of them the row's.
    expect(commits).toHaveBeenCalledTimes(3)
    expect(rowRenders).toHaveBeenCalledTimes(1)
  })

  it('runs one timer for many rows, and none once they are gone', () => {
    act(() =>
      root.render(
        Array.from({ length: 40 }, (_, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: a fixed list.
          <Row key={i} conversation={working(NOW - i * MIN)} />
        )),
      ),
    )
    expect(vi.getTimerCount()).toBe(1)
    act(() => root.render(null))
    expect(vi.getTimerCount()).toBe(0)
  })

  it('says only the word when it did not hear the work begin', () => {
    act(() => root.render(<Row conversation={working(undefined)} />))
    expect(host.textContent).toBe('Working')
    expect(vi.getTimerCount()).toBe(0)
  })

  it('shows the age at rest', () => {
    act(() =>
      root.render(
        <Row conversation={{ ...working(undefined), status: 'idle' }} />,
      ),
    )
    expect(host.textContent).toBe('5m')
    expect(host.querySelector('[data-status]')).toBeNull()
    pass(MIN)
    expect(host.textContent).toBe('6m')
    // The age moved on by itself, the row stood still.
    expect(rowRenders).toHaveBeenCalledTimes(1)
  })
})
