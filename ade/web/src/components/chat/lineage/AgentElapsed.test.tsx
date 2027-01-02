// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AgentElapsed, deriveSubagentElapsedMs } from './AgentElapsed'

const START = 1_000_000
let root: Root
let host: HTMLElement
const draw = (
  status: string,
  startedAt: number | null,
  completedAt: number | null = null,
  compact = false,
) =>
  act(() =>
    root.render(
      <AgentElapsed
        agent={{ status, startedAt, completedAt }}
        compact={compact}
      />,
    ),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({ now: START })
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('the time an agent took', () => {
  it('counts while it works, stands still once it finished, and stops its timer', () => {
    draw('running', START - 5_000)
    expect(host.textContent).toBe('5s')
    vi.advanceTimersByTime(2_000)
    expect(host.textContent).toBe('7s')
    draw('completed', START, START + 62_000)
    vi.advanceTimersByTime(9_000)
    expect(host.textContent).toBe('1m 02s')
    expect(vi.getTimerCount()).toBe(0)
  })

  it('is short in a row', () => {
    const took = (ms: number) => {
      draw('completed', START, START + ms, true)
      return host.textContent
    }
    expect([14_000, 62_000, 3_900_000, 40_000_000].map(took)).toEqual([
      '14s',
      '1m',
      '1h 05m',
      '11h',
    ])
  })

  it('says nothing it cannot know', () => {
    draw('completed', START)
    expect(host.textContent).toBe('')
    draw('running', null)
    expect(host.textContent).toBe('')
    draw('disconnected', START)
    expect(host.textContent).toBe('')
    // This tab's clock is behind the engine's.
    expect(
      deriveSubagentElapsedMs(
        { status: 'running', startedAt: START, completedAt: null },
        START - 800,
      ),
    ).toBe(0)
  })
})
