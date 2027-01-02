// @vitest-environment jsdom
import { readFileSync } from 'node:fs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TimelineStrip } from '../../../../../packages/traces-ui/src/components/timeline/TimelineStrip'
import { PageHeldContext } from '../../../../../packages/traces-ui/src/host'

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

const activity = { current: 0 }
let covered = false
const isCovered = () => covered
const show = (spans: Span[]) =>
  act(async () =>
    root.render(
      <PageHeldContext value={isCovered}>
        <TimelineStrip
          spans={spans}
          isPaused={false}
          lastActivityRef={activity}
        />
      </PageHeldContext>,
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
  activity.current = 0
  covered = false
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

it('glides on when it wakes, in small steps and not in one jump', async () => {
  await show([span('old', 20_000, 10_000)])
  await framesIn(30_000)
  const parked = shift()
  activity.current = Date.now()
  // The largest way it goes from one frame to the next.
  let last = parked
  let largest = 0
  for (let ms = 0; ms < 2_250; ms += 16) {
    await framesIn(16)
    largest = Math.max(largest, last - shift())
    last = shift()
  }
  const whole = parked - last
  expect(whole).toBeGreaterThan(200)
  expect(largest).toBeLessThan(whole / 4)
})

it('moves nothing in a hidden tab', async () => {
  await show([span('new', 100)])
  await framesIn(500)
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(true)
  // A browser runs no frames there either.
  frames.mockImplementation(() => 1)
  await framesIn(100)
  const before = shift()
  // Also past the strip's five-second look at what is still running, and when
  // it is drawn for another reason.
  await framesIn(12_000)
  expect(shift()).toBe(before)
  await show([span('new', 100), span('other', 100)])
  expect(shift()).toBe(before)
  // Seen again, it moves at once.
  hidden.mockReturnValue(false)
  await act(async () => {
    document.dispatchEvent(new Event('visibilitychange'))
  })
  expect(shift()).not.toBe(before)
})

it('rests behind another page, and goes on where the time is by then', async () => {
  // Its end is held back with the rest of the feed, so it runs on here.
  await show([span('new', 100)])
  await framesIn(500)
  covered = true
  await framesIn(1_000)
  const before = shift()
  expect(await framesIn(12_000)).toBe(0)
  expect(shift()).toBe(before)
  // Seen again: within the next tick, and as smooth as ever from there.
  covered = false
  await framesIn(300)
  expect(shift()).not.toBe(before)
  expect(await framesIn(1_000)).toBeGreaterThan(40)
})

it('the live dot animates only what needs no painting', () => {
  const css = readFileSync('src/index.css', 'utf8')
  const steps = css.match(/@keyframes live-dot \{([\s\S]*?)\n\}/)?.[1] ?? ''
  expect(steps).toMatch(/opacity/)
  expect(steps).toMatch(/transform: scale/)
  expect(steps).not.toMatch(
    /box-shadow|background|width|height|top|left|filter/,
  )
})
