// @vitest-environment jsdom
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { Message } from '@/types/chat'
import {
  TimelineMinimap,
  type TimelineMinimapHandle,
  type TimelineMinimapPlace,
} from './TimelineMinimap'
import { TimelineMinimapRowsContext } from './TimelineMinimapPreview'
import { deriveTimelineMinimapItems } from './timeline-minimap-items'
import type { FlatTimelineRow } from './transcript-window'

const RAIL = 100
const wide: TimelineMinimapPlace = {
  paneHeight: 900,
  insetLeft: 24,
  insetTop: 28,
  hitStripLeft: 32,
  hitStripWidth: 40,
  hasPersistentGutter: true,
}

let host: HTMLElement
let root: Root
const map = createRef<TimelineMinimapHandle>()
const jumps: string[] = []
const stripMap = new Map<string, HTMLSpanElement>()
const onSelect = ({ id }: { id: string }) => jumps.push(id)
const onStripsChange = () => {}

const turns = (from: number, to: number): FlatTimelineRow[] =>
  Array.from({ length: to - from }, (_, offset) => {
    const n = from + offset
    const messages: Message[] = [
      { id: `u${n}`, role: 'user', content: `Ask **${n}**`, createdAt: 0 },
      {
        id: `a${n}`,
        role: 'assistant',
        content: `Reply ${n}`,
        stopReason: 'end',
        createdAt: 0,
      },
    ]
    return messages.map(
      (message): FlatTimelineRow => ({
        kind: 'message',
        key: message.id,
        message,
        staggerIndex: 0,
      }),
    )
  }).flat()

const draw = (rows: FlatTimelineRow[], place = wide) =>
  act(() =>
    root.render(
      <TooltipProvider>
        <TimelineMinimapRowsContext value={rows}>
          <TimelineMinimap
            ref={map}
            pane={host}
            place={place}
            items={deriveTimelineMinimapItems(rows)}
            stripMap={stripMap}
            onStripsChange={onStripsChange}
            onSelect={onSelect}
          />
        </TimelineMinimapRowsContext>
      </TooltipProvider>,
    ),
  )

const get = <T extends HTMLElement>(selector: string) => {
  const node = host.querySelector<T>(selector)
  if (!node) throw new Error(`no ${selector}`)
  return node
}
const rail = () => get<HTMLButtonElement>('[aria-label^="Jump to message"]')
const arrow = (label: string) =>
  get<HTMLButtonElement>(`[aria-label="${label}"]`)
const preview = () =>
  host.querySelector<HTMLElement>('[data-minimap-preview]')?.textContent
const strips = () => host.querySelectorAll('[data-minimap-strip]').length

const key = (name: string) => {
  const event = new KeyboardEvent('keydown', {
    key: name,
    bubbles: true,
    cancelable: true,
  })
  act(() => void rail().dispatchEvent(event))
  return event
}
const mouse = (type: string, target: Element, init: MouseEventInit = {}) =>
  act(
    () =>
      void target.dispatchEvent(
        new MouseEvent(type, { bubbles: true, cancelable: true, ...init }),
      ),
  )
/** React hears of an enter and a leave through `mouseover` and `mouseout`. */
const enter = (target: Element) => mouse('mouseover', target)
const leave = (target: Element) =>
  mouse('mouseout', target, { relatedTarget: document.body })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // The rail from y 100 to 200: the one box the map reads itself.
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
    ...new DOMRect(),
    top: 100,
    height: RAIL,
  } as DOMRect)
  jumps.length = 0
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host.appendChild(document.createElement('div')))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('is not there for fewer than two messages', () => {
  draw(turns(0, 1))
  expect(host.querySelector('button')).toBeNull()
  draw(turns(0, 2))
  expect(strips()).toBe(2)
})

it('previews the message pointed at and its reply, following the pointer', () => {
  draw(turns(0, 11))
  expect(preview()).toBeUndefined()
  enter(rail())
  mouse('mousemove', rail(), { clientY: 150 })
  expect(preview()).toBe('Ask 5Reply 5')
  mouse('mousemove', rail(), { clientY: 200 })
  expect(preview()).toBe('Ask 10Reply 10')
  leave(rail())
  expect(preview()).toBeUndefined()
})

it('an open preview follows the reply being written', () => {
  const rows = turns(0, 3)
  draw(rows)
  mouse('mousemove', rail(), { clientY: 200 })
  const last = rows[5]
  if (last.kind !== 'message' || last.message.role !== 'assistant') throw last
  draw([
    ...rows.slice(0, 5),
    { ...last, message: { ...last.message, content: 'Reply 2 goes on' } },
  ])
  expect(preview()).toBe('Ask 2Reply 2 goes on')
})

it('a click jumps to the message under the pointer', () => {
  draw(turns(0, 11))
  mouse('click', rail(), { clientY: 130, detail: 1 })
  expect(jumps).toEqual(['u3'])
})

it('the arrows go to the turn before and after, and stop at the ends', () => {
  draw(turns(0, 3))
  act(() => map.current?.setCurrentIndex(1))
  mouse('click', arrow('Previous turn'), { detail: 1 })
  mouse('click', arrow('Next turn'), { detail: 1 })
  expect(jumps).toEqual(['u0', 'u2'])
  act(() => map.current?.setCurrentIndex(0))
  expect(arrow('Previous turn').disabled).toBe(true)
  expect(arrow('Next turn').disabled).toBe(false)
  act(() => map.current?.setAtEnd(true))
  expect(arrow('Next turn').disabled).toBe(true)
})

it('the keys walk the messages from the one being read, and say which', () => {
  draw(turns(0, 5))
  act(() => map.current?.setCurrentIndex(2))
  act(() => rail().focus())
  const label = () => rail().getAttribute('aria-label')
  expect(label()).toBe('Jump to message: Ask 2')
  expect(key('ArrowDown').defaultPrevented).toBe(true)
  expect(label()).toBe('Jump to message: Ask 3')
  key('End')
  key('ArrowDown')
  expect(label()).toBe('Jump to message: Ask 4')
  key('Home')
  key('ArrowUp')
  expect(label()).toBe('Jump to message: Ask 0')
  // Enter and Space are a click without a pointer.
  mouse('click', rail(), { detail: 0 })
  expect(jumps).toEqual(['u0'])
})

it('Escape closes the preview and keeps the focus; a second one goes on', () => {
  draw(turns(0, 3))
  act(() => rail().focus())
  expect(preview()).toBe('Ask 0Reply 0')
  const heard = vi.fn()
  document.addEventListener('keydown', heard)
  expect(key('Escape').defaultPrevented).toBe(true)
  expect(preview()).toBeUndefined()
  expect(document.activeElement).toBe(rail())
  expect(key('Escape').defaultPrevented).toBe(false)
  document.removeEventListener('keydown', heard)
  act(() => rail().blur())
  expect(preview()).toBeUndefined()
})

it('many messages share strips, and each can still be jumped to', () => {
  draw(turns(0, 220))
  expect(strips()).toBe(133)
  expect(stripMap.size).toBe(220)
  act(() => rail().focus())
  key('Home')
  for (let press = 0; press < 7; press++) key('ArrowDown')
  mouse('click', rail(), { detail: 0 })
  expect(jumps).toEqual(['u7'])
})

it('with little room it is there for a mouse only, and hidden until used', () => {
  const narrow = { ...wide, hitStripLeft: 0, hitStripWidth: 8 }
  draw(turns(0, 3), { ...narrow, hasPersistentGutter: false })
  const hit = get('[data-testid="timeline-minimap"]')
  const painted = get('[data-minimap-painted]')
  for (const layer of [hit, painted]) {
    expect([...layer.classList]).toEqual(
      expect.arrayContaining(['hidden', 'pointer-fine:block']),
    )
  }
  expect(painted.classList).toContain('opacity-0')
  enter(rail())
  expect(painted.classList).not.toContain('opacity-0')
  leave(rail())
  expect(painted.classList).toContain('opacity-0')
  draw(turns(0, 3), wide)
  expect(painted.classList).not.toContain('hidden')
})

it('a selection dragged across it goes through, until the button is up', () => {
  draw(turns(0, 3))
  const strip = rail().parentElement as HTMLElement
  mouse('mousemove', rail(), { buttons: 1 })
  expect(strip.classList).toContain('pointer-events-none')
  expect(preview()).toBeUndefined()
  mouse('mouseup', document.body, { buttons: 0 })
  expect(strip.classList).toContain('pointer-events-auto')
})

it('a tap jumps and leaves no preview behind; a mouse gets it again', () => {
  draw(turns(0, 11))
  // What a browser sends for a tap, down to the move some repeat after it.
  mouse('touchstart', rail())
  enter(rail())
  mouse('mousemove', rail(), { clientY: 150 })
  mouse('click', rail(), { clientY: 150, detail: 1 })
  mouse('mousemove', rail(), { clientY: 150 })
  expect(jumps).toEqual(['u5'])
  expect(preview()).toBeUndefined()
  // Lines of an older page are not held back either.
  draw(turns(0, 12))
  expect(strips()).toBe(12)
  const move = new Event('pointermove', { bubbles: true })
  Object.assign(move, { pointerType: 'mouse', movementX: 3, movementY: 0 })
  act(() => void rail().dispatchEvent(move))
  mouse('mousemove', rail(), { clientY: 100 })
  expect(preview()).toBe('Ask 0Reply 0')
})

it('an older page waits while the pointer is on the map', () => {
  draw(turns(10, 21))
  enter(rail())
  mouse('mousemove', rail(), { clientY: 150 })
  expect(preview()).toBe('Ask 15Reply 15')
  draw(turns(0, 21))
  expect([strips(), preview()]).toEqual([11, 'Ask 15Reply 15'])
  mouse('click', rail(), { clientY: 150, detail: 1 })
  expect(jumps).toEqual(['u15'])
  leave(rail())
  expect(strips()).toBe(21)
})

it('the arrows reach the older page at once', () => {
  draw(turns(10, 21))
  enter(arrow('Previous turn'))
  draw(turns(0, 21))
  act(() => map.current?.setCurrentIndex(10))
  expect(strips()).toBe(11)
  mouse('click', arrow('Previous turn'), { detail: 1 })
  expect(jumps).toEqual(['u9'])
})
