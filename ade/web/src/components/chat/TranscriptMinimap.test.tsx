// @vitest-environment jsdom
import { act, type ComponentProps, Profiler } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message as MessageType } from '@/types/chat'

/** Every message and every map drawn since the last `length = 0`. */
const { drawn, maps } = vi.hoisted(() => ({
  drawn: [] as string[],
  maps: [] as string[],
}))
vi.mock('./Message', async (original) => {
  const actual = await original<typeof import('./Message')>()
  return {
    ...actual,
    Message: (props: ComponentProps<typeof actual.Message>) => {
      drawn.push(props.message.id)
      return <actual.Message {...props} />
    },
  }
})
vi.mock('./TimelineMinimap', async (original) => {
  const actual = await original<typeof import('./TimelineMinimap')>()
  return {
    ...actual,
    TimelineMinimap: (props: ComponentProps<typeof actual.TimelineMinimap>) => (
      <Profiler id="map" onRender={(id) => maps.push(id)}>
        <actual.TimelineMinimap {...props} />
      </Profiler>
    ),
  }
})

import { MessageList } from './MessageList'
import type { StepToTurn } from './TranscriptMinimap'

/* A layout as small as the list needs: a pane of 800px, 400px beside the
   messages, and rows of 100px (a user's) or 700px (a reply) in one column. */
const PANE = 800
const heightOf = (node: Element): number => {
  if (node.matches('[data-transcript-spacer]')) {
    const slot = /calc\((-?[\d.]+)px/.exec(node.getAttribute('style') ?? '')
    return Math.max(0, Number(slot?.[1] ?? 0))
  }
  const row = node.getAttribute('data-message-row')
  return row ? (row.startsWith('u') ? 100 : 700) : 0
}
const contentHeight = (list: Element) =>
  [...(list.querySelector('.chat-message-stack')?.children ?? [])].reduce(
    (sum, child) => sum + heightOf(child),
    0,
  )
const isList = (node: Element) => node.matches('[data-message-list]')
const boxOf = (node: Element): [top: number, height: number, left: number] => {
  if (isList(node)) return [0, PANE, 0]
  const list = node.closest('[data-message-list]')
  if (!list) return [0, 0, 0]
  if (node.matches('.chat-message-stack')) {
    return [-list.scrollTop, contentHeight(list), 400]
  }
  if (!node.parentElement?.matches('.chat-message-stack')) return [0, 0, 0]
  let top = -list.scrollTop
  for (let at = node.previousElementSibling; at; at = at.previousElementSibling)
    top += heightOf(at)
  return [top, heightOf(node), 400]
}

let host: HTMLDivElement
let root: Root
let frames = new Map<number, FrameRequestCallback>()
let frameId = 0
let scrolledTo = 0

/** Reports the size of what it observes when that changed, as a frame ends. */
class FrameResizeObserver {
  static all = new Set<FrameResizeObserver>()
  private seen = new Map<Element, number>()
  constructor(private readonly report: ResizeObserverCallback) {
    FrameResizeObserver.all.add(this)
  }
  observe(node: Element) {
    this.seen.set(node, -1)
  }
  unobserve(node: Element) {
    this.seen.delete(node)
  }
  disconnect() {
    this.seen.clear()
  }
  deliver() {
    const entries = [...this.seen].flatMap(([target, before]) => {
      const [, blockSize] = boxOf(target)
      if (blockSize === before) return []
      this.seen.set(target, blockSize)
      const size = [{ blockSize, inlineSize: 760 }]
      return [{ target, borderBoxSize: size } as unknown as ResizeObserverEntry]
    })
    if (entries.length) this.report(entries, this)
  }
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('ResizeObserver', FrameResizeObserver)
  frames = new Map()
  vi.stubGlobal('requestAnimationFrame', (run: FrameRequestCallback) => {
    frames.set(++frameId, run)
    return frameId
  })
  vi.stubGlobal('cancelAnimationFrame', (id: number) => frames.delete(id))
  const proto = HTMLElement.prototype
  vi.spyOn(proto, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    const [top, height, left] = boxOf(this)
    return new DOMRect(left, top, 760, height)
  })
  for (const name of ['offsetHeight', 'clientHeight'] as const)
    vi.spyOn(proto, name, 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return boxOf(this)[1]
    })
  vi.spyOn(proto, 'scrollHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return isList(this) ? contentHeight(this) : 0
  })
  proto.scrollTo = function (this: HTMLElement, to?: unknown) {
    this.scrollTop = (to as ScrollToOptions).top ?? 0
  }
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  FrameResizeObserver.all.clear()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const turns = (from: number, to: number): MessageType[] =>
  Array.from({ length: to - from }, (_, offset): MessageType[] => {
    const n = from + offset
    return [
      { id: `u${n}`, role: 'user', content: `Ask ${n}`, createdAt: 0 },
      {
        id: `a${n}`,
        role: 'assistant',
        content: `Reply ${n}`,
        stopReason: 'end',
        createdAt: 0,
      },
    ]
  }).flat()

type ListProps = Partial<ComponentProps<typeof MessageList>>
const render = (messages: MessageType[], props: ListProps = {}) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <MessageList messages={messages} {...props} />
      </TooltipProvider>,
    ),
  )
/** What a browser does in a frame: scroll events, animation frames, sizes. */
const nextFrame = () => {
  act(() => {
    if (list().scrollTop !== scrolledTo) {
      scrolledTo = list().scrollTop
      list().dispatchEvent(new Event('scroll'))
    }
    const due = [...frames.values()]
    frames.clear()
    for (const run of due) run(performance.now())
  })
  act(() => {
    for (const observer of FrameResizeObserver.all) observer.deliver()
  })
}
const settle = () => {
  for (let frame = 0; frame < 4; frame++) nextFrame()
}
/** Draws the list and waits until its opening veil is gone and its map, a file
 *  of its own, is there. */
const open = async (messages: MessageType[], props?: ListProps) => {
  render(messages, props)
  settle()
  act(() => void vi.advanceTimersByTime(1_000))
  await act(async () => void (await import('./TranscriptMinimap')))
  settle()
}
const list = () => host.querySelector('[data-message-list]') as HTMLElement
const map = () => host.querySelector('[data-testid="timeline-minimap"]')
const strips = () => [
  ...host.querySelectorAll<HTMLElement>('[data-minimap-strip]'),
]
const lit = () =>
  strips().flatMap((strip, n) => (strip.dataset.inView === 'true' ? [n] : []))
const scrollTo = (top: number) => {
  act(() => {
    list().dispatchEvent(new WheelEvent('wheel', { deltaY: -1, bubbles: true }))
    list().scrollTop = top
  })
  settle()
}
const topOf = (id: string) =>
  host.querySelector(`[data-message-row="${id}"]`)?.getBoundingClientRect().top
const press = (label: string) => {
  act(() =>
    host.querySelector<HTMLElement>(`[aria-label^="${label}"]`)?.click(),
  )
  settle()
}

it('has a line per message, and none in a side chat', async () => {
  await open(turns(0, 40))
  expect(strips()).toHaveLength(40)
  act(() => root.unmount())
  root = createRoot(host)
  await open(turns(0, 40), { sideChat: true })
  expect(map()).toBeNull()
})

it('lights the turns in view, also inside a long reply and for rows never mounted', async () => {
  await open(turns(0, 60))
  // The stack floats at its end: the last reply and its question.
  expect(lit()).toEqual([59])
  scrollTo(0)
  expect(lit()).toEqual([0])
  // Within one reply no question is on screen.
  const top = topOf('a1') as number
  scrollTo(list().scrollTop + top - 100)
  expect(lit()).toEqual([1])
})

it('jumps land the message 24px under the top and stop following', async () => {
  await open(turns(0, 60))
  expect(list().dataset.tailScroll).toBe('following')
  press('Previous turn')
  expect(topOf('u58')).toBe(24)
  expect(list().dataset.tailScroll).toBe('paused')
  press('Previous turn')
  expect(topOf('u57')).toBe(24)
  press('Next turn')
  expect(topOf('u58')).toBe(24)
})

it('goes from turn to turn by key, as with the arrows, and stays at the ends', async () => {
  const step: { current: StepToTurn | null } = { current: null }
  const go = (delta: 1 | -1) => {
    act(() => step.current?.(delta))
    settle()
  }
  await open(turns(0, 60), { turnStepRef: step })
  go(-1)
  expect(topOf('u58')).toBe(24)
  go(-1)
  go(-1)
  expect(topOf('u56')).toBe(24)
  go(1)
  expect(topOf('u57')).toBe(24)
  scrollTo(0)
  go(-1)
  expect(list().scrollTop).toBe(0)
})

it('from the keyboard to a message that is not mounted', async () => {
  await open(turns(0, 60))
  expect(topOf('u0')).toBeUndefined()
  const rail = host.querySelector('[aria-label^="Jump to message"]')
  act(() => (rail as HTMLElement).focus())
  act(
    () =>
      void rail?.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Home', bubbles: true }),
      ),
  )
  press('Jump to message')
  // Nothing is above the first message, so it stands at the very top.
  expect(topOf('u0')).toBeCloseTo(0)
})

it('scrolling draws the map, and no row that was there', async () => {
  await open(turns(0, 60))
  scrollTo(9_000)
  const mounted = new Set(
    [...host.querySelectorAll('.chat-message-stack > [data-message-row]')].map(
      (row) => row.getAttribute('data-message-row'),
    ),
  )
  drawn.length = 0
  maps.length = 0
  for (let step = 0; step < 8; step++) scrollTo(list().scrollTop - 100)
  // A message that scrolls in is drawn for the first time; none is drawn again.
  expect(drawn.filter((id) => mounted.has(id))).toEqual([])
  expect(new Set(drawn).size).toBe(drawn.length)
  expect(maps.length).toBeGreaterThan(0)
  // Not once per step: only when the turn being read changes.
  expect(maps.length).toBeLessThan(8)
})

it('a word of a reply does not draw the map', async () => {
  const live = (words: number): MessageType => ({
    id: 'live',
    role: 'assistant',
    content: 'word '.repeat(words),
    streaming: true,
    createdAt: 1,
  })
  const history = turns(0, 20)
  await open([...history, live(1)])
  expect(map()).not.toBeNull()
  maps.length = 0
  for (let words = 2; words <= 12; words++) {
    render([...history, live(words)])
    nextFrame()
  }
  expect(maps).toEqual([])
})
