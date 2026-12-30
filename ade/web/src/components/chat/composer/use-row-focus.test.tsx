// @vitest-environment jsdom
import { act, useRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { useRowFocus } from './use-row-focus'

let root: Root
let desktop: boolean

function Box({ controls }: { controls: string[] }) {
  const shell = useRef<HTMLDivElement>(null)
  useRowFocus(shell)
  return (
    <div ref={shell}>
      <textarea className="composer-editor" />
      <div className="composer-desktop-toolbar">
        <button type="button" data-chat-options-trigger="">
          plus
        </button>
        {controls.includes('agent') ? (
          <button type="button" id="agent">
            Reviewer
          </button>
        ) : null}
        <span className="composer-send">
          {controls.includes('stop') ? (
            <button
              type="button"
              id="stop"
              disabled={controls.includes('nothing to send')}
            >
              Stop
            </button>
          ) : null}
        </span>
      </div>
    </div>
  )
}

const find = (selector: string) =>
  document.querySelector<HTMLElement>(selector) as HTMLElement
const show = async (...controls: string[]) => {
  await act(async () => root.render(<Box controls={controls} />))
  await act(async () => vi.advanceTimersByTimeAsync(40))
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({ matches: desktop }))
  desktop = true
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('a choice that goes back to its default hands the focus to "+"', async () => {
  await show('agent')
  find('#agent').focus()
  await show()
  expect(document.activeElement).toBe(find('[data-chat-options-trigger]'))
})

it('Stop hands it to the words, but opens no keyboard on a touch screen', async () => {
  await show('stop')
  find('#stop').focus()
  await show()
  expect(document.activeElement).toBe(find('.composer-editor'))

  desktop = false
  await show('stop')
  find('#stop').focus()
  await show()
  expect(document.activeElement).toBe(find('[data-chat-options-trigger]'))
})

it('hands it on in a drawer too, where a phone has its side chat', async () => {
  document.body.setAttribute('role', 'dialog')
  await show('agent')
  find('#agent').focus()
  await show()
  document.body.removeAttribute('role')
  expect(document.activeElement).toBe(find('[data-chat-options-trigger]'))
})

it('a Send with nothing to send keeps no focus', async () => {
  await show('stop')
  find('#stop').focus()
  await show('stop', 'nothing to send')
  expect(document.activeElement).toBe(find('.composer-editor'))
})

// Prevents: typing into the chat beside the one you write in.
it('remembers nothing of whoever went on by key', async () => {
  const other = document.body.appendChild(document.createElement('input'))
  await show('agent')
  find('#agent').focus()
  other.focus()
  await show()
  other.remove()
  await show()
  expect(document.activeElement).toBe(document.body)
})

it('takes nothing from whoever went on somewhere else', async () => {
  const other = document.body.appendChild(document.createElement('input'))
  await show('agent')
  find('#agent').focus()
  other.focus()
  await show()
  expect(document.activeElement).toBe(other)

  await show('agent')
  find('#agent').focus()
  document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }))
  await show()
  expect(document.activeElement).toBe(document.body)
})
