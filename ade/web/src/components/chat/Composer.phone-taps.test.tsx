// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { Composer } from './Composer'

let root: Root

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // A phone: narrow, with a finger.
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: !query.includes('min-width'),
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const stopped = (type: string, target: Element) => {
  const event = new MouseEvent(type, { bubbles: true, cancelable: true })
  target.dispatchEvent(event)
  return event.defaultPrevented
}

const show = (compact: boolean, composerActions?: ReactNode) =>
  act(async () =>
    root.render(
      <Composer
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={vi.fn()}
        compact={compact}
        composerActions={composerActions}
      />,
    ),
  )

// Prevents: "+", the model and Send doing nothing. Playwright's WebKit drops the
// click of a tap whose pointerdown is stopped; mousedown is what moves the focus.
it.each([
  ['the phone row', false, '.composer-mobile-toolbar'],
  ['the one-row composer', true, '[data-composer-compact]'],
])('a tap in %s keeps the caret, and its click', async (_, compact, row) => {
  await show(compact)
  const buttons = [
    ...document.querySelectorAll(
      `${row} :is([aria-label="attach files, model and settings"], [aria-label="send message"])`,
    ),
    // The desktop's row is there too, and only CSS hides it.
  ].filter((button) => !button.closest('.composer-desktop-toolbar'))
  expect(buttons).toHaveLength(2)
  for (const button of buttons) {
    expect(stopped('mousedown', button)).toBe(true)
    expect(stopped('pointerdown', button)).toBe(false)
    expect(stopped('touchstart', button)).toBe(false)
  }
})

// Prevents: a search in a sheet of this row that a tap can't get into.
it('a field that a button opened elsewhere gets the focus', async () => {
  await show(false, createPortal(<input aria-label="search" />, document.body))
  const field = document.querySelector('[aria-label="search"]') as Element
  expect(stopped('mousedown', field)).toBe(false)
})
