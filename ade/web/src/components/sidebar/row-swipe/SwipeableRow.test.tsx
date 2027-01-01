// @vitest-environment jsdom
import { act, type ComponentProps, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { changeRowSwipe, ROW_SWIPES_KEY } from '@/lib/row-swipes'
import { SwipeableRow } from './SwipeableRow'

const WIDTH = 360
/** Two buttons of 58px, and a long swipe past 58 % of the row. */
const OPEN = '116px'

let root: Root
let host: HTMLElement
let clock: number
const did = vi.fn()

type Props = ComponentProps<typeof SwipeableRow>
const chat: Props['chat'] = {
  archived: false,
  asleep: false,
  pinned: false,
  canArchive: true,
  canSnooze: true,
  canWake: true,
  canPin: true,
}
const draw = (state: Partial<Props['chat']> = {}, more?: ReactNode) =>
  act(() =>
    root.render(
      <SwipeableRow
        title="Alpha"
        chat={{ ...chat, ...state }}
        onArchive={(archived) => did(archived ? 'archive' : 'unarchive')}
        onPin={(pinned) => did(pinned ? 'pin' : 'unpin')}
        onSnooze={(to) => did('snooze', to)}
        onWake={() => did('wake')}
      >
        <button type="button" data-row="" onClick={() => did('open')}>
          Alpha
        </button>
        {more}
      </SwipeableRow>,
    ),
  )

const row = () => host.querySelector<HTMLElement>('[data-row]') as HTMLElement
const swiped = () =>
  (host.firstElementChild as HTMLElement).style.getPropertyValue('--row-swiped')
const names = () =>
  [...host.querySelectorAll('[data-row-actions] button')].map((button) =>
    button.getAttribute('aria-label'),
  )

/** A finger's event, `ms` after the one before. */
function finger(
  type: string,
  x: number,
  y = 20,
  { ms = 50, on = row() as Element, pointerType = 'touch', pointer = 1 } = {},
) {
  clock += ms
  const event = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    clientX: x,
    clientY: y,
  })
  Object.defineProperties(event, {
    pointerId: { value: pointer },
    pointerType: { value: pointerType },
    isPrimary: { value: pointer === 1 },
    timeStamp: { value: clock },
  })
  act(() => {
    on.dispatchEvent(event)
  })
  return event
}
/** Slowly, so only the way counts: it starts to swipe 10px in. */
function swipe(px: number, options?: Parameters<typeof finger>[3]) {
  finger('pointerdown', 300, 20, options)
  finger('pointermove', 290, 20, options)
  finger('pointermove', 290 - px, 20, options)
  finger('pointerup', 290 - px, 20, { ...options, ms: 200 })
}
/** A finger's tap, with what comes before the click. */
function tap(on: Element = row()) {
  finger('pointerdown', 260, 20, { on })
  finger('pointerup', 260, 20, { on })
  finger('mousedown', 260, 20, { on, ms: 1 })
  click(on)
}
const click = (on: Element = row()) =>
  act(() => {
    on.dispatchEvent(
      new MouseEvent('click', { bubbles: true, cancelable: true, detail: 1 }),
    )
  })
/** The lines of the open Snooze menu. */
const times = () => [
  ...document.querySelectorAll('[data-slot="dropdown-menu-item"]'),
]
const pass = (ms: number) => act(() => vi.advanceTimersByTime(ms))

beforeEach(() => {
  vi.useFakeTimers()
  localStorage.removeItem(ROW_SWIPES_KEY)
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(WIDTH)
  did.mockClear()
  clock = 0
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.useRealTimers()
  vi.restoreAllMocks()
})

describe('a swipe on a chat', () => {
  it('leaves its two buttons open when it is short', () => {
    draw()
    expect(names()).toEqual([])
    swipe(60)
    expect(swiped()).toBe(OPEN)
    expect(names()).toEqual(['archive Alpha', 'snooze Alpha'])
    pass(3000)
    expect(did).not.toHaveBeenCalled()
  })

  it('goes back when it is shorter than that', () => {
    draw()
    swipe(40)
    pass(300)
    expect(swiped()).toBe('0px')
    expect(names()).toEqual([])
  })

  it('opens for a quick flick, not for one that rested', () => {
    draw()
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 260, 20, { ms: 20 })
    finger('pointerup', 260, 20, { ms: 5 })
    expect(swiped()).toBe(OPEN)
    tap()
    pass(300)
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 260, 20, { ms: 20 })
    finger('pointerup', 260, 20, { ms: 200 })
    expect(swiped()).toBe('0px')
  })

  it('goes on under a second finger', () => {
    draw()
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 230)
    finger('pointerdown', 100, 20, { pointer: 2 })
    finger('pointermove', 90, 20, { pointer: 2 })
    finger('pointerup', 90, 20, { pointer: 2 })
    finger('pointermove', 60)
    finger('pointerup', 60, 20, { ms: 200 })
    pass(250)
    expect(did.mock.calls).toEqual([['archive']])
  })

  it('ends when its buttons change under the finger', () => {
    draw({ canArchive: false })
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 60)
    draw()
    finger('pointermove', 50)
    finger('pointerup', 50, 20, { ms: 200 })
    pass(3000)
    expect(did).not.toHaveBeenCalled()
    expect(swiped()).toBe('0px')
  })

  // Prevents: archiving a chat that was at work when the finger came down.
  it('is none when its buttons change under a finger that rests', () => {
    draw({ canArchive: false })
    finger('pointerdown', 300)
    draw()
    finger('pointermove', 290)
    finger('pointermove', 60)
    finger('pointerup', 60, 20, { ms: 200 })
    pass(3000)
    expect(did).not.toHaveBeenCalled()
    expect(names()).toEqual([])
  })

  it('is followed when the row is no longer under the finger', () => {
    draw()
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 230, 20, { on: document.body })
    finger('pointerup', 230, 20, { on: document.body, ms: 200 })
    expect(swiped()).toBe(OPEN)
  })

  it('is not one in the menus and dialogs of the row', () => {
    const elsewhere = document.body.appendChild(document.createElement('p'))
    draw({}, createPortal(<i data-far="" />, elsewhere))
    const far = document.querySelector('[data-far]') as Element
    swipe(230, { on: far })
    pass(3000)
    expect(names()).toEqual([])
    expect(did).not.toHaveBeenCalled()
    elsewhere.remove()
  })

  it('archives when it is long, once the row is away', () => {
    draw()
    swipe(230)
    expect(swiped()).toBe(`${WIDTH}px`)
    expect(did).not.toHaveBeenCalled()
    pass(250)
    expect(did.mock.calls).toEqual([['archive']])
  })

  // Prevents: no long swipe at all where the row is hardly wider than its buttons.
  it('archives in a narrow list too', () => {
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(144)
    draw()
    swipe(110)
    expect(swiped()).toBe(OPEN)
    // A little to and fro on the open row is no long swipe.
    swipe(20)
    pass(300)
    expect(did).not.toHaveBeenCalled()
    expect(swiped()).toBe(OPEN)
    tap()
    pass(300)
    swipe(138)
    pass(300)
    expect(did.mock.calls).toEqual([['archive']])
  })

  it('brings the row back when the chat is still there', () => {
    draw()
    swipe(230)
    pass(250)
    pass(1000)
    expect(swiped()).toBe('0px')
    expect(did).toHaveBeenCalledTimes(1)
  })

  it('takes a long swipe back that is not let go', () => {
    draw()
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 40)
    expect((host.firstElementChild as HTMLElement).dataset.armed).toBe('first')
    finger('pointermove', 280)
    finger('pointerup', 280, 20, { ms: 200 })
    pass(300)
    expect(did).not.toHaveBeenCalled()
    expect(swiped()).toBe('0px')
  })

  it('does not archive what was archived elsewhere in the meantime', () => {
    draw()
    swipe(230)
    draw({ archived: true })
    pass(3000)
    expect(did).not.toHaveBeenCalled()
  })

  it('leaves up and down, and to the right, to the browser', () => {
    draw()
    finger('pointerdown', 300, 20)
    finger('pointermove', 298, 32)
    finger('pointermove', 100, 40)
    finger('pointerup', 100, 40)
    expect(names()).toEqual([])
    finger('pointerdown', 100)
    finger('pointermove', 120)
    finger('pointermove', 20)
    finger('pointerup', 20)
    expect(names()).toEqual([])
    expect(did).not.toHaveBeenCalled()
  })

  it('goes back when the browser takes the finger', () => {
    draw()
    finger('pointerdown', 300)
    finger('pointermove', 290)
    finger('pointermove', 40)
    finger('pointercancel', 40)
    pass(300)
    expect(swiped()).toBe('0px')
    expect(did).not.toHaveBeenCalled()
  })

  it('is nothing for a mouse', () => {
    draw()
    swipe(230, { pointerType: 'mouse' })
    pass(3000)
    expect(names()).toEqual([])
    expect(did).not.toHaveBeenCalled()
  })

  it('opens no menu and lifts no row meanwhile', () => {
    draw()
    finger('pointerdown', 300)
    expect(finger('contextmenu', 300).defaultPrevented).toBe(false)
    finger('pointermove', 200)
    expect(names()).toEqual([])
    finger('pointerdown', 300)
    finger('pointermove', 290)
    expect(finger('contextmenu', 290).defaultPrevented).toBe(true)
    expect(finger('dragstart', 290).defaultPrevented).toBe(true)
  })

  it('does nothing on a chat that can do nothing', () => {
    draw({ canArchive: false, canSnooze: false })
    swipe(230)
    pass(3000)
    expect(names()).toEqual([])
    expect(did).not.toHaveBeenCalled()
  })

  it('stops at the button when there is no first one', () => {
    draw({ canArchive: false })
    swipe(230)
    expect(swiped()).toBe('58px')
    expect(names()).toEqual(['snooze Alpha'])
    pass(3000)
    expect(did).not.toHaveBeenCalled()
  })

  it('is the way back for a chat that was put away', () => {
    draw({ archived: true })
    swipe(60)
    expect(names()).toEqual(['unarchive Alpha'])
    draw({ asleep: true })
    pass(300)
    expect(names()).toEqual([])
    swipe(230)
    pass(250)
    expect(did.mock.calls).toEqual([['wake']])
  })
})

describe('the open row', () => {
  it('closes by a tap on it, which opens no chat', () => {
    draw()
    swipe(60)
    // The click some browsers send after a swipe is no tap.
    click()
    expect(swiped()).toBe(OPEN)
    tap()
    pass(300)
    expect(swiped()).toBe('0px')
    expect(did).not.toHaveBeenCalled()
    tap()
    expect(did.mock.calls).toEqual([['open']])
  })

  it.each([
    [
      'a tap elsewhere',
      () => finger('pointerdown', 5, 5, { on: document.body }),
    ],
    [
      'scrolling',
      () => act(() => void host.dispatchEvent(new Event('scroll'))),
    ],
    [
      'Escape',
      () =>
        act(
          () =>
            void document.dispatchEvent(
              new KeyboardEvent('keydown', { key: 'Escape' }),
            ),
        ),
    ],
  ])('closes by %s', (_name, leave) => {
    draw()
    swipe(60)
    leave()
    pass(300)
    expect(names()).toEqual([])
  })

  it('archives by its button', () => {
    draw()
    swipe(60)
    const [archive] = host.querySelectorAll('[data-row-actions] button')
    tap(archive)
    // Tapped twice, it is still archived once.
    pass(150)
    tap(archive)
    pass(1500)
    expect(did.mock.calls).toEqual([['archive']])
  })

  it('presses nothing on the row that a tap closes', () => {
    const pressed = vi.fn()
    draw({}, <button type="button" data-menu="" onMouseDown={pressed} />)
    const menu = host.querySelector('[data-menu]') as Element
    swipe(60)
    tap(menu)
    pass(300)
    expect(swiped()).toBe('0px')
    expect(pressed).not.toHaveBeenCalled()
    tap(menu)
    expect(pressed).toHaveBeenCalledTimes(1)
  })

  it('leaves a tap to what keeps its pointers to itself, as a badge does', () => {
    const pressed = vi.fn()
    draw(
      {},
      <button
        type="button"
        data-badge=""
        onPointerDown={(event) => event.stopPropagation()}
        onClick={pressed}
      />,
    )
    const badge = host.querySelector('[data-badge]') as Element
    swipe(20)
    pass(300)
    tap(badge)
    expect(pressed).toHaveBeenCalledTimes(1)
    swipe(60, { on: badge })
    expect(swiped()).toBe(OPEN)
    tap(badge)
    pass(300)
    expect(swiped()).toBe('0px')
    expect(pressed).toHaveBeenCalledTimes(1)
  })

  it('pins once when it is tapped twice', () => {
    act(() => changeRowSwipe('full', 'pin'))
    draw()
    swipe(60)
    const [pin] = host.querySelectorAll('[data-row-actions] button')
    tap(pin)
    draw({ pinned: true })
    pass(100)
    tap(pin)
    pass(1500)
    expect(did.mock.calls).toEqual([['pin']])
    expect(swiped()).toBe('0px')
  })

  it('archives once when its buttons change as it leaves', () => {
    draw()
    swipe(60)
    const [archive] = host.querySelectorAll('[data-row-actions] button')
    tap(archive)
    pass(100)
    draw({ canSnooze: false })
    tap(archive)
    expect(swiped()).toBe(`${WIDTH}px`)
    pass(1500)
    expect(did.mock.calls).toEqual([['archive']])
    expect(swiped()).toBe('0px')
  })

  it('stays open for Snooze tapped while it was closing', () => {
    draw()
    swipe(60)
    tap()
    pass(100)
    tap(host.querySelectorAll('[data-row-actions] button')[1])
    pass(500)
    expect(swiped()).toBe(OPEN)
    tap(times()[0])
    pass(500)
    expect(did.mock.calls.map(([what]) => what)).toEqual(['snooze'])
    swipe(60)
    expect(swiped()).toBe(OPEN)
  })

  it('archives by its second button, without the first', () => {
    act(() => changeRowSwipe('full', 'pin'))
    act(() => changeRowSwipe('second', 'archive'))
    draw()
    swipe(60)
    const [pin, archive] = host.querySelectorAll('[data-row-actions] button')
    tap(archive)
    expect((host.firstElementChild as HTMLElement).dataset.armed).toBe('second')
    tap(pin)
    pass(1500)
    expect(did.mock.calls).toEqual([['archive']])
  })

  it('stays while something else scrolls', () => {
    draw()
    swipe(60)
    const beside = document.body.appendChild(document.createElement('div'))
    act(() => void beside.dispatchEvent(new Event('scroll')))
    pass(300)
    expect(swiped()).toBe(OPEN)
    beside.remove()
  })

  it('keeps the times open when the chat finishes meanwhile', () => {
    draw({ canArchive: false })
    swipe(60)
    tap(host.querySelector('[data-row-actions] button') as Element)
    pass(50)
    draw()
    pass(300)
    tap(times()[0])
    pass(500)
    expect(did.mock.calls.map(([what]) => what)).toEqual(['snooze'])
    did.mockClear()
    // And the row swipes on.
    swipe(230)
    pass(250)
    expect(did.mock.calls).toEqual([['archive']])
  })

  it('closes the times when it can not be snoozed any more', () => {
    draw()
    swipe(60)
    tap(host.querySelectorAll('[data-row-actions] button')[1])
    pass(50)
    expect(times()).not.toEqual([])
    draw({ canSnooze: false })
    pass(500)
    expect(times()).toEqual([])
    swipe(230)
    pass(250)
    expect(did.mock.calls).toEqual([['archive']])
  })

  it('asks how long to snooze after a long swipe', () => {
    act(() => changeRowSwipe('full', 'snooze'))
    draw()
    swipe(230)
    pass(50)
    expect(swiped()).toBe(OPEN)
    expect(times().at(-1)?.textContent).toBe('Custom…')
    tap(times()[0])
    pass(500)
    expect(did).toHaveBeenCalledTimes(1)
    expect(did.mock.calls[0][0]).toBe('snooze')
    expect(swiped()).toBe('0px')
  })

  it('pins, and stays where it is', () => {
    act(() => changeRowSwipe('full', 'pin'))
    draw()
    swipe(230)
    expect(did.mock.calls).toEqual([['pin']])
    pass(300)
    expect(swiped()).toBe('0px')
  })
})
