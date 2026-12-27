// @vitest-environment jsdom

import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { usePullHidesKeyboard } from './use-pull-hides-keyboard'

const ANDROID = 'Mozilla/5.0 (Linux; Android 16; Pixel 10) Chrome/143.0.0.0'
const IPHONE = 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_2 like Mac OS X)'

let container: HTMLDivElement
let root: Root

let isPulling: () => boolean

function Chat({ empty = false }: { empty?: boolean }) {
  const list = useRef<HTMLElement>(null)
  isPulling = usePullHidesKeyboard(list)
  return (
    <>
      {empty ? null : (
        <section ref={list} id="list">
          <input id="inside" />
        </section>
      )}
      <div id="draft" ref={editable} tabIndex={-1}>
        half a message
      </div>
    </>
  )
}

const byId = (id: string) => document.getElementById(id) as HTMLElement

/** The message box is a contenteditable, which jsdom doesn't implement. */
function editable(node: HTMLElement | null) {
  if (node) Object.defineProperty(node, 'isContentEditable', { value: true })
}

function touchFirst(matches: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: matches && query === '(pointer: coarse)',
  }))
}

type Point = [x: number, y: number]

function touch(type: string, first?: Point, second?: Point, on = 'list') {
  const event = new Event(type, { bubbles: true })
  const points = [first, second].filter((point) => point !== undefined)
  Object.assign(event, {
    touches: points.map(([clientX, clientY]) => ({ clientX, clientY })),
  })
  byId(on).dispatchEvent(event)
}

function drag(from: Point, to: Point) {
  touch('touchstart', from)
  touch('touchmove', to)
}

function userAgent(value: string) {
  Object.defineProperty(navigator, 'userAgent', { value, configurable: true })
}

/** iOS shrinks only the visual viewport for its keyboard. */
function keyboardHeight(height: number) {
  vi.stubGlobal('innerHeight', 800)
  vi.stubGlobal('visualViewport', { height: 800 - height, scale: 1 })
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  userAgent(ANDROID)
  touchFirst(true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
  await act(async () => root.render(<Chat />))
  byId('draft').focus()
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
  Reflect.deleteProperty(navigator, 'userAgent')
})

const typing = () => document.activeElement === byId('draft')

describe('pulling the conversation', () => {
  it('puts the keyboard away and keeps the draft', () => {
    drag([100, 200], [104, 230])
    expect(typing()).toBe(false)
    expect(byId('draft').textContent).toBe('half a message')
  })

  it.each<[string, Point]>([
    ['a tap that slips', [100, 210]],
    ['a push up, to the newest', [100, 100]],
    ['a drag across, in a table or code', [180, 230]],
  ])('leaves it for %s', (_, to) => {
    drag([100, 200], to)
    expect(typing()).toBe(true)
  })

  it('leaves it for a pinch', () => {
    touch('touchstart', [100, 200], [200, 300])
    touch('touchmove', [100, 260], [200, 300])
    expect(typing()).toBe(true)
  })

  it('leaves a field in the conversation itself', () => {
    byId('inside').focus()
    drag([100, 200], [100, 260])
    expect(document.activeElement).toBe(byId('inside'))
  })

  it('works in a chat that was empty at first', async () => {
    await act(async () => root.render(<Chat key="new" empty />))
    await act(async () => root.render(<Chat key="new" />))
    byId('draft').focus()
    drag([100, 200], [100, 230])
    expect(typing()).toBe(false)
  })

  it('leaves a pull that begins outside the conversation', () => {
    touch('touchstart', [100, 200], undefined, 'draft')
    touch('touchmove', [100, 260], undefined, 'draft')
    expect(typing()).toBe(true)
  })

  it('is over once the finger pushes back up', () => {
    drag([100, 200], [100, 260])
    expect(isPulling()).toBe(true)
    touch('touchmove', [100, 250])
    expect(isPulling()).toBe(true)
    touch('touchmove', [100, 240])
    expect(isPulling()).toBe(false)
  })

  it('does not last when the end of a pull never came', () => {
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000)
    drag([100, 200], [100, 260])
    now.mockReturnValue(90_000)
    expect(isPulling()).toBe(true)
    touch('touchstart', [100, 200])
    now.mockReturnValue(90_800)
    expect(isPulling()).toBe(false)
    now.mockRestore()
  })

  it('says so until the page has settled after the finger lifted', () => {
    const now = vi.spyOn(performance, 'now').mockReturnValue(1000)
    expect(isPulling()).toBe(false)
    drag([100, 200], [100, 230])
    now.mockReturnValue(60_000)
    expect(isPulling()).toBe(true)
    touch('touchend')
    now.mockReturnValue(60_600)
    expect(isPulling()).toBe(true)
    now.mockReturnValue(60_800)
    expect(isPulling()).toBe(false)

    // Nothing was typed in: the next pull is an ordinary scroll.
    drag([100, 200], [100, 230])
    expect(isPulling()).toBe(false)
    now.mockRestore()
  })

  it('leaves it on a laptop with a touchscreen', () => {
    touchFirst(false)
    drag([100, 200], [100, 260])
    expect(typing()).toBe(true)
  })

  it('on iOS, only while the keyboard covers the page', () => {
    userAgent(IPHONE)
    keyboardHeight(0)
    drag([100, 200], [100, 260])
    expect(typing()).toBe(true)
    keyboardHeight(336)
    drag([100, 200], [100, 260])
    expect(typing()).toBe(false)
  })
})
