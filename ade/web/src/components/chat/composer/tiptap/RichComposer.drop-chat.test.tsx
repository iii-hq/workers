// @vitest-environment jsdom
import type { Editor } from '@tiptap/core'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { CHAT_DRAG_MIME, startChatDrag } from '@/lib/chat-drag'
import { fixtureMentionRuntime } from '@/lib/mentions/fixtures'
import { iiiMentionRuntime, setMentionRuntime } from '@/lib/mentions/runtime'
import { RichComposerFromProps } from './like-classic/props.fixture'

/**
 * A chat from the chat list let go on the rich composer's chat. What the drag
 * does around the box is the same as in `Composer.drop-chat.test`.
 */

const HERE = 'console-here'
const OTHER = 'console-7d1e'
const CHIP = `@session(id="${OTHER}")`
const titles: Record<string, string> = {
  [HERE]: 'this chat',
  [OTHER]: 'investigate flaky login test',
}

let root: Root
const onTextChange = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: false,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  const nowhere = new DOMRect()
  for (const prototype of [Range.prototype, Element.prototype]) {
    Object.assign(prototype, {
      getClientRects: () => [nowhere],
      getBoundingClientRect: () => nowhere,
    })
  }
  Object.assign(document, { elementFromPoint: () => null })
  onTextChange.mockReset()
  setMentionRuntime(fixtureMentionRuntime)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  window.dispatchEvent(new Event('dragend'))
  document.body.innerHTML = ''
  setMentionRuntime(iiiMentionRuntime)
  vi.unstubAllGlobals()
})

const later = () => new Promise((resolve) => setTimeout(resolve, 20))

const render = (
  props: Partial<ComponentProps<typeof RichComposerFromProps>> = {},
) =>
  act(async () => {
    root.render(
      <TooltipProvider>
        <section data-chat-session-id={HERE}>
          <p data-transcript="">an earlier message</p>
          <RichComposerFromProps
            model="made-up::model"
            modelOptions={[]}
            permissionMode="manual"
            thinkingLevel="default"
            onModelChange={vi.fn()}
            onThinkingLevelChange={vi.fn()}
            onPermissionModeChange={vi.fn()}
            onSubmit={vi.fn()}
            onTextChange={onTextChange}
            sessionId={HERE}
            chatTitle={(id) => titles[id]}
            {...props}
          />
        </section>
      </TooltipProvider>,
    )
    // The mention providers load.
    await later()
  })
const editor = () =>
  (
    document.querySelector('.composer-rich') as unknown as {
      editor: Editor
    }
  ).editor
const chip = () => document.querySelector('[data-worker-mention="session"]')
const saved = () => onTextChange.mock.lastCall?.[0]

/** The whole gesture, as a row of the chat list starts it. */
async function dropChat(id: string) {
  const data: Record<string, string> = { [CHAT_DRAG_MIME]: id }
  const dataTransfer = {
    types: Object.keys(data),
    files: [],
    // What the browser proposes; the chat has to answer.
    dropEffect: 'move',
    setData: () => {},
    getData: (type: string) => data[type] ?? '',
  }
  startChatDrag(dataTransfer as unknown as DataTransfer, id)
  let words = ''
  for (const type of ['dragenter', 'dragover', 'drop']) {
    const event = new MouseEvent(type, { bubbles: true, cancelable: true })
    Object.defineProperty(event, 'dataTransfer', { value: dataTransfer })
    if (type === 'drop') words = document.body.textContent ?? ''
    await act(async () => {
      document.querySelector('[data-transcript]')?.dispatchEvent(event)
      await later()
    })
  }
  return { words, dropEffect: dataTransfer.dropEffect }
}

it('makes the chip of a dropped chat, and one undo takes it out', async () => {
  await render({ initialText: 'compare this with' })
  const { words, dropEffect } = await dropChat(OTHER)
  expect(dropEffect).toBe('copy')
  expect(words).toContain('Drop to mention this chat')
  expect(chip()?.textContent).toContain('investigate flaky login test')
  expect(saved()).toBe(`compare this with ${CHIP} `)
  expect(editor().isFocused).toBe(true)
  await act(async () => editor().commands.undo())
  expect(chip()).toBeNull()
  expect(saved()).toBe('compare this with')
})

it.each([
  ['at the caret', 'compare with that', 9, 9, `compare ${CHIP} with that`],
  ['behind selected words', 'compare that', 1, 8, `compare ${CHIP}  that`],
  ['behind a bracket', 'see (', 6, 6, `see (${CHIP} `],
])('puts it %s', async (_, initialText, from, to, expected) => {
  await render({ initialText })
  await act(async () => editor().commands.setTextSelection({ from, to }))
  await dropChat(OTHER)
  expect(saved()).toBe(expected)
})

it('goes behind code, which holds only text', async () => {
  const code = '```\nconst a = 1\n```'
  await render({ initialText: code })
  await act(async () => editor().commands.setTextSelection(4))
  await dropChat(OTHER)
  expect(chip()).not.toBeNull()
  expect(saved()).toBe(`${code}\n${CHIP} `)
  await act(async () => editor().commands.undo())
  expect(saved()).toBe(code)
})

// Prevents: the mention's own letters in the code, where nobody reads them.
it.each([
  ['Select All over words and code', 'see\n```\na = 1\n```', 0, 99],
  ['words into inline code', 'see `a = 1` there', 2, 8],
])('goes to the end from %s', async (_, initialText, from, to) => {
  await render({ initialText })
  const { size } = editor().state.doc.content
  await act(async () =>
    to > size
      ? editor().commands.selectAll()
      : editor().commands.setTextSelection({ from, to }),
  )
  await dropChat(OTHER)
  expect(chip()).not.toBeNull()
  expect(saved().replace(CHIP, '').trim()).toBe(initialText)
  expect(saved().endsWith(`${CHIP} `)).toBe(true)
})

it('goes behind selected words that began in code', async () => {
  const code = '```\na = 1\n```'
  await render({ initialText: `${code}\nsee that there` })
  let words = 0
  editor().state.doc.forEach((block, at) => {
    if (block.type.name === 'paragraph') words = at + 1
  })
  await act(async () =>
    editor().commands.setTextSelection({ from: 2, to: words + 'see'.length }),
  )
  await dropChat(OTHER)
  expect(saved()).toBe(`${code}\nsee ${CHIP}  that there`)
})

it('puts it into an empty box', async () => {
  await render()
  await dropChat(OTHER)
  expect(saved()).toBe(`${CHIP} `)
})

it('does nothing while no worker offers @session', async () => {
  setMentionRuntime({ ...fixtureMentionRuntime, listProviders: async () => [] })
  await render()
  expect((await dropChat(OTHER)).dropEffect).toBe('none')
  expect(onTextChange).not.toHaveBeenCalled()
})

it.each([
  ['the chat itself', HERE, {}],
  ['a chat nobody knows', 'console-gone', {}],
  ['a blocked box', OTHER, { blocked: true }],
  ['a box without a chat list', OTHER, { chatTitle: undefined }],
])('does nothing for %s', async (_, id, props) => {
  await render({ initialText: 'half a thought', ...props })
  const { words, dropEffect } = await dropChat(id)
  expect(dropEffect).toBe('none')
  expect(words).not.toContain('Drop to mention')
  expect(chip()).toBeNull()
  expect(onTextChange).not.toHaveBeenCalled()
})
