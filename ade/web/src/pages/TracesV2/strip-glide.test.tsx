// @vitest-environment jsdom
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

const activity = { current: 0 }
const show = (spans: Span[]) =>
  act(async () =>
    root.render(
      <TimelineStrip
        spans={spans}
        isPaused={false}
        lastActivityRef={activity}
      />,
    ),
  )
/** How far the time axis is shifted, in pixels. */
const shift = () => {
  const track = [...host.querySelectorAll<HTMLElement>('[style]')].find((el) =>
    el.style.transform.startsWith('translate3d'),
  )
  return Number(
    /translate3d\((-?[\d.]+)px/.exec(track?.style.transform ?? '')?.[1],
  )
}
const pass = (ms: number) => act(async () => vi.advanceTimersByTime(ms))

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
  activity.current = 0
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

it('glides on when it wakes, in small steps and not in one jump', async () => {
  await show([span('old', 20_000, 10_000)])
  await pass(30_000)
  const parked = shift()
  activity.current = Date.now()
  // The largest way it goes from one frame to the next.
  let last = parked
  let largest = 0
  for (let ms = 0; ms < 2_250; ms += 16) {
    await pass(16)
    largest = Math.max(largest, last - shift())
    last = shift()
  }
  const whole = parked - last
  expect(whole).toBeGreaterThan(200)
  expect(largest).toBeLessThan(whole / 4)
})
