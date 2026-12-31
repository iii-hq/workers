// @vitest-environment jsdom

import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  $getSelection,
  $isTextNode,
  CLEAR_EDITOR_COMMAND,
  INSERT_PARAGRAPH_COMMAND,
  type LexicalEditor,
  type TextNode,
  UNDO_COMMAND,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { FileHit } from '@/lib/file-search'
import { LexicalShell } from '../LexicalShell'

/** Escape in the menus of the usual message box: `/`, `@` and `#`. */

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

let container: HTMLDivElement
let root: Root
let editor: LexicalEditor
const onSubmit = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // The menu measures the caret and its frame; jsdom does neither.
  Object.defineProperty(Range.prototype, 'getBoundingClientRect', {
    configurable: true,
    value: () => new DOMRect(),
  })
  Element.prototype.scrollIntoView = () => {}
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  onSubmit.mockReset()
  found = [file]
  call.mockReset()
  call.mockImplementation(async (fn: string) =>
    fn === 'directory::skills::list'
      ? { skills: [{ id: 'review', title: 'review', description: 'Reads.' }] }
      : undefined,
  )
  container = document.body.appendChild(document.createElement('div'))
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  Reflect.deleteProperty(Range.prototype, 'getBoundingClientRect')
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    await new Promise<void>((resolve) => setTimeout(resolve, 250))
  })
const file: FileHit = { path: 'src/review.ts', kind: 'file' }
let found: FileHit[] = []

async function open(text: string) {
  await act(async () => {
    root.render(
      <LexicalShell
        clearToken={0}
        onChange={() => {}}
        onSubmit={onSubmit}
        searchFiles={async () => found}
        initialContent={(instance) => {
          editor = instance
          const line = $createParagraphNode().append($createTextNode(text))
          $getRoot().append(line)
        }}
      />,
    )
  })
  await edit(() => $getRoot().selectEnd())
}
const edit = async (change: () => void) => {
  await act(async () => editor.update(change, { discrete: true }))
  await settle()
}
const type = async (text: string) => {
  for (const char of text) {
    await act(async () =>
      editor.update(() => $getSelection()?.insertText(char), {
        discrete: true,
      }),
    )
  }
  await settle()
}
const $line = (): TextNode => {
  const node = $getRoot().getFirstDescendant()
  if (!$isTextNode(node)) throw new Error('no text')
  return node
}
const select = (from: number, to = from) =>
  edit(() => void $line().select(from, to))
const undo = async () => {
  await act(async () => void editor.dispatchCommand(UNDO_COMMAND, undefined))
  await edit(() => $getRoot().selectEnd())
}
const words = () =>
  editor.getEditorState().read(() => $getRoot().getTextContent())
const press = async (key: 'Enter' | 'Escape' | '@') => {
  const keyCode = { Enter: 13, Escape: 27, '@': 50 }[key]
  await act(async () => {
    container.querySelector('[aria-label="message composer"]')?.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        code: key,
        keyCode,
        bubbles: true,
        cancelable: true,
      }),
    )
  })
  await settle()
}
const isOpen = () => document.querySelector('[role="option"]') !== null

// Prevents: Enter that puts a row in, for a menu that was closed.
it.each(['/', '@', '#'])(
  'leaves %s closed while somebody types on',
  async (sign) => {
    await open(`ask ${sign}re`)
    expect(isOpen()).toBe(true)
    await press('Escape')
    expect(isOpen()).toBe(false)
    await type('v')
    expect(isOpen()).toBe(false)
    await press('Enter')
    expect(onSubmit).toHaveBeenCalledOnce()
    expect(words()).toBe(`ask ${sign}rev`)
  },
)

it('is still closed when the caret comes back, or words came before it', async () => {
  await open('ask @re')
  await press('Escape')
  await select(0)
  await type('Please ')
  await select('Please ask @re'.length)
  expect(words()).toBe('Please ask @re')
  expect(isOpen()).toBe(false)
})

it.each([
  ['a line is made of it', (at: number) => select(at), '\n'],
  ['a sign is typed in front of it', (at: number) => select(at), '@x '],
])('is still closed when %s', async (_, place, before) => {
  await open('ask @re')
  await press('Escape')
  await place('ask '.length)
  if (before === '\n') {
    await edit(() => {
      editor.dispatchCommand(INSERT_PARAGRAPH_COMMAND, undefined)
    })
  } else {
    await type(before)
  }
  await edit(() => $getRoot().selectEnd())
  await type('v')
  expect(words()).toMatch(/@rev$/)
  expect(isOpen()).toBe(false)
})

it('opens for a new sign right in front of the closed one', async () => {
  await open('@re')
  await press('Escape')
  await select(0)
  await type('@re')
  expect(words()).toBe('@re@re')
  expect(isOpen()).toBe(true)
  await edit(() => $getRoot().selectEnd())
  await edit(() => $getSelection()?.insertText(' '))
  await select('@re'.length)
  await type(' ')
  await edit(() => void $line().select('@re @re'.length, '@re @re'.length))
  expect(words()).toBe('@re @re ')
  expect(isOpen()).toBe(false)
})

it('stays the closed one when an equal sign before it is deleted', async () => {
  await open('@re @re')
  await press('Escape')
  await select(0, '@re '.length)
  await edit(() => $getSelection()?.insertText(''))
  await edit(() => $getRoot().selectEnd())
  expect(words()).toBe('@re')
  expect(isOpen()).toBe(false)
})

// Prevents: an Escape that was for the running answer, and a menu that never
// opens for the sign after it.
it('closes only a menu that is on screen', async () => {
  found = []
  await open('thanks @re')
  expect(isOpen()).toBe(false)
  await press('Escape')
  found = [file]
  await type('v')
  expect(isOpen()).toBe(true)
})

// Prevents: the same, for a menu that went away when something was selected.
it.each(['/', '@', '#'])(
  'does not close %s when its menu is already gone',
  async (sign) => {
    await open(`ask ${sign}re`)
    expect(isOpen()).toBe(true)
    await select(`ask ${sign}r`.length, `ask ${sign}re`.length)
    expect(isOpen()).toBe(false)
    await press('Escape')
    await edit(() => $getRoot().selectEnd())
    await type('v')
    expect(isOpen()).toBe(true)
  },
)

it('is still closed in a sent draft that an undo brings back', async () => {
  await open('ask @re')
  await press('Escape')
  await act(
    async () => void editor.dispatchCommand(CLEAR_EDITOR_COMMAND, undefined),
  )
  expect(words()).toBe('')
  await undo()
  expect(words()).toBe('ask @re')
  expect(isOpen()).toBe(false)
})

// Prevents: a menu that misses the first sign after one undo too many.
it('opens for a sign typed after an undo that had nothing to undo', async () => {
  await open('')
  await type('@')
  expect(isOpen()).toBe(true)
  await press('Escape')
  await undo()
  expect(words()).toBe('')
  await undo()
  await press('@')
  await type('@')
  expect(isOpen()).toBe(true)
})

it('is closed again when an undo brings it back', async () => {
  await open('ask @re')
  await press('Escape')
  await select('ask '.length, 'ask @re'.length)
  await edit(() => $getSelection()?.insertText(''))
  expect(words()).toBe('ask ')
  await undo()
  expect(words()).toBe('ask @re')
  expect(isOpen()).toBe(false)
})

it('opens for another sign, and for the same one typed anew', async () => {
  await open('ask @re')
  await press('Escape')
  await type(' @re')
  expect(isOpen()).toBe(true)
  await press('Escape')
  await select('ask '.length, 'ask @re @re'.length)
  await edit(() => $getSelection()?.insertText(''))
  expect(words()).toBe('ask ')
  await type('@re')
  expect(isOpen()).toBe(true)
})

it('opens for a sign typed over the closed one', async () => {
  await open('@re')
  await press('Escape')
  await select(0, 3)
  await type('@re')
  expect(words()).toBe('@re')
  expect(isOpen()).toBe(true)
})
