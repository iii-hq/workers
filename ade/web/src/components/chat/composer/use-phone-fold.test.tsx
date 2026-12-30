// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { usePhoneFold } from './use-phone-fold'

let root: Root

function Box({ held = false, enabled = true }) {
  const shell = useRef<HTMLDivElement>(null)
  const { folded } = usePhoneFold(shell, { enabled, held })
  return (
    <section data-chat-session-id="one">
      <p>words of the conversation</p>
      <div ref={shell} data-folded={folded}>
        <textarea aria-label="message" />
        <button type="button">model</button>
      </div>
    </section>
  )
}

const find = (selector: string) =>
  document.querySelector<HTMLElement>(selector) as HTMLElement
const folded = () => find('[data-folded]').dataset.folded === 'true'
const show = (props: { held?: boolean; enabled?: boolean } = {}) =>
  act(async () => root.render(<Box {...props} />))
const open = () => act(async () => find('textarea').focus())
const tap = (selector: string) =>
  act(async () => {
    find(selector).click()
  })

/** A finger that goes down on the conversation, moves and is lifted. */
const drag = (distance: number) =>
  act(async () => {
    const on = find('p')
    const send = (type: string, clientY: number | null) => {
      const event = new Event(type, { bubbles: true })
      Object.assign(event, {
        touches: clientY === null ? [] : [{ clientY }],
      })
      on.dispatchEvent(event)
    }
    send('touchstart', 300)
    send('touchmove', 300 + distance)
    send('touchend', null)
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

describe('the message box of a phone', () => {
  it('is one line until somebody writes in it', async () => {
    await show()
    expect(folded()).toBe(true)
    await open()
    expect(folded()).toBe(false)
  })

  it('stays open when a tap on its own button takes the focus', async () => {
    await show()
    await open()
    // iOS: the field loses the focus before the tap has landed.
    await act(async () => find('textarea').blur())
    expect(folded()).toBe(false)
    await tap('button')
    expect(folded()).toBe(false)
  })

  it('folds with a finished tap on the conversation, not before', async () => {
    await show()
    await open()
    await act(async () => {
      find('p').dispatchEvent(new Event('pointerdown', { bubbles: true }))
      const touch = new Event('touchstart', { bubbles: true })
      find('p').dispatchEvent(Object.assign(touch, { touches: [{}] }))
      find('textarea').blur()
    })
    expect(folded()).toBe(false)
    await tap('p')
    expect(folded()).toBe(true)
  })

  it('folds after a pull on the conversation, once nobody types', async () => {
    await show()
    await open()
    await drag(80)
    expect(folded()).toBe(false)
    await act(async () => find('textarea').blur())
    await drag(4)
    expect(folded()).toBe(false)
    await drag(80)
    expect(folded()).toBe(true)
  })

  it('opens with a tap on a field that never lost the focus', async () => {
    await show()
    await open()
    await tap('p')
    expect(folded()).toBe(true)
    expect(document.activeElement).toBe(find('textarea'))
    await tap('textarea')
    expect(folded()).toBe(false)
  })

  it('stays open for what a sheet or a menu outside the chat is told', async () => {
    const sheet = document.body.appendChild(document.createElement('dialog'))
    await show()
    await open()
    await act(async () => sheet.click())
    expect(folded()).toBe(false)
  })

  it('stays open while something is in it', async () => {
    await show({ held: true })
    expect(folded()).toBe(false)
    await tap('p')
    expect(folded()).toBe(false)
    // Whatever took it out was pressed in the box: it folds with the next tap.
    await show({ held: false })
    expect(folded()).toBe(false)
    await tap('p')
    expect(folded()).toBe(true)
  })

  // Prevents: a box that folds under the last letter somebody takes back.
  it('a tap beside words in it is not remembered', async () => {
    await show()
    await open()
    await show({ held: true })
    await tap('p')
    await show({ held: false })
    expect(folded()).toBe(false)
  })

  it('never folds where it may not', async () => {
    await show({ enabled: false })
    expect(folded()).toBe(false)
  })
})
