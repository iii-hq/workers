// @vitest-environment jsdom

import { $getRoot, type LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

// Lexical asks once, when it is imported, whether the browser has
// `beforeinput` and is Apple's. jsdom has no `getTargetRanges`. An iPad says
// it is a Mac, which is the harder case: Lexical doesn't take it for iOS.
vi.hoisted(() => {
  Object.defineProperty(InputEvent.prototype, 'getTargetRanges', {
    value: () => [],
    configurable: true,
  })
  Object.defineProperty(navigator, 'userAgent', {
    value:
      'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.2 Safari/605.1.15',
    configurable: true,
  })
})

import { LexicalShell, loadEditorText } from './LexicalShell'

let container: HTMLDivElement
let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret to scroll it into view; jsdom has no layout.
  Range.prototype.getBoundingClientRect = () => new DOMRect()
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query === '(pointer: coarse)',
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  // The on-screen keyboard covers 336 of the page's 800 pixels.
  vi.stubGlobal('innerHeight', 800)
  vi.stubGlobal('visualViewport', { height: 464, scale: 1 })
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  Reflect.deleteProperty(Range.prototype, 'getBoundingClientRect')
  vi.unstubAllGlobals()
})

/** The browser's own Return: the key, then the edit unless it was cancelled. */
async function pressReturn(editable: HTMLElement, shiftKey: boolean) {
  const key = new KeyboardEvent('keydown', {
    key: 'Enter',
    code: 'Enter',
    keyCode: 13,
    shiftKey,
    bubbles: true,
    cancelable: true,
  })
  await act(async () => editable.dispatchEvent(key))
  if (!key.defaultPrevented) {
    const edit = new InputEvent('beforeinput', {
      inputType: 'insertParagraph',
      bubbles: true,
      cancelable: true,
    })
    await act(async () => editable.dispatchEvent(edit))
  }
  return key
}

describe("Return on an iPad's on-screen keyboard", () => {
  it.each([
    ['is left to the browser', false],
    ['with its Shift on is a new line of its own too', true],
  ])('%s', async (_, shiftKey) => {
    const onSubmit = vi.fn()
    await act(async () =>
      root.render(
        <LexicalShell clearToken={0} onChange={() => {}} onSubmit={onSubmit} />,
      ),
    )
    const editable = container.querySelector(
      '[contenteditable="true"]',
    ) as HTMLElement & { __lexicalEditor: LexicalEditor }
    const editor = editable.__lexicalEditor
    await act(async () => {
      loadEditorText(editor, 'hello')
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    await act(async () =>
      editor.update(() => {
        $getRoot().selectEnd()
      }),
    )
    const key = await pressReturn(editable, shiftKey)

    expect(key.defaultPrevented).toBe(shiftKey)
    expect(onSubmit).not.toHaveBeenCalled()
    // Two paragraphs, not a line break in one: "- " can start a list there.
    expect(
      editor.getEditorState().read(() => $getRoot().getChildrenSize()),
    ).toBe(2)
  })
})
