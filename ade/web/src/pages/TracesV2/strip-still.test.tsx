// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TimelineStrip } from '../../../../../packages/traces-ui/src/components/timeline/TimelineStrip'

type Span = React.ComponentProps<typeof TimelineStrip>['spans'][number]

const NOW = 1_800_000_000_000
const span = (id: string, startedAgo: number, endedAgo?: number): Span => ({
  trace_id: `trace-${id}`,
  span_id: id,
  name: id,
  start_time_unix_nano: (Date.now() - startedAgo) * 1e6,
  end_time_unix_nano:
    endedAgo === undefined ? 0 : (Date.now() - endedAgo) * 1e6,
  status: 'ok',
  attributes: [],
  events: [],
  links: [],
})

let root: Root
let host: HTMLDivElement
let frames: ReturnType<typeof vi.spyOn>

const show = (spans: Span[]) =>
  act(async () => root.render(<TimelineStrip spans={spans} isPaused={false} />))
/** Frames asked for while `ms` pass. */
async function framesIn(ms: number): Promise<number> {
  frames.mockClear()
  await act(async () => vi.advanceTimersByTime(ms))
  return frames.mock.calls.length
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers({
    now: NOW,
    toFake: [
      'Date',
      'setInterval',
      'clearInterval',
      'setTimeout',
      'clearTimeout',
      'requestAnimationFrame',
      'cancelAnimationFrame',
      'performance',
    ],
  })
  vi.stubGlobal('matchMedia', () =>
    Object.assign(new EventTarget(), { matches: false }),
  )
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
      unobserve() {}
    },
  )
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(600)
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(100)
  frames = vi.spyOn(globalThis, 'requestAnimationFrame')
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('draws no frames once everything is done and the time axis stands still', async () => {
  await show([span('old', 90_000, 80_000)])
  await framesIn(10_000)
  expect(await framesIn(5_000)).toBe(0)
})

it('follows the clock at every frame while something runs, and starts again', async () => {
  await show([span('old', 90_000, 80_000)])
  await framesIn(10_000)
  await show([span('old', 90_000, 80_000), span('new', 100)])
  expect(await framesIn(1_000)).toBeGreaterThan(40)
})

it('the live dot animates only what needs no painting', () => {
  const css = readFileSync('src/index.css', 'utf8')
  const steps = css.match(/@keyframes live-dot \{([\s\S]*?)\n\}/)?.[1] ?? ''
  expect(steps).toMatch(/opacity/)
  expect(steps).not.toMatch(/box-shadow|background|width|height/)
})
