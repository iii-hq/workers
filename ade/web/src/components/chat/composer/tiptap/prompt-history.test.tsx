// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { handoffMessage } from '@/lib/chat-handoff'
import type { Message, UserMessage } from '@/types/chat'
import { RichComposerFromProps } from './like-classic/props.fixture'
import { sentPrompts } from './prompt-history'

type Props = ComponentProps<typeof RichComposerFromProps>
let root: Root
const onSubmit = vi.fn()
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
  vi.clearAllMocks()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const user = (id: string, content: string, more: Partial<UserMessage> = {}) =>
  ({ id, role: 'user', content, createdAt: 0, ...more }) as Message
const chat = (...messages: Message[]): Props['sent'] => ({
  prompts: () => sentPrompts(messages),
  waits: false,
})
const render = (props: Partial<Props> = {}) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <RichComposerFromProps
          model="made-up::model"
          modelOptions={[]}
          permissionMode="manual"
          thinkingLevel="default"
          onModelChange={vi.fn()}
          onThinkingLevelChange={vi.fn()}
          onPermissionModeChange={vi.fn()}
          onSubmit={onSubmit}
          onTextChange={onTextChange}
          autoFocus
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () =>
  (field() as unknown as { editor: import('@tiptap/core').Editor }).editor
const words = () => [...field().children].map((p) => p.textContent).join('\n')
const press = (key: string) =>
  act(async () => {
    field().dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })
const type = (text: string) =>
  act(async () => {
    editor().view.focus()
    editor().view.dispatch(editor().state.tr.insertText(text))
  })

const three = chat(user('1', 'one'), user('2', 'two'), user('3', 'three'))

it('walks back and forward, and ends at the empty box', async () => {
  await render({ sent: three })
  const seen = []
  for (const key of ['Up', 'Up', 'Up', 'Up', 'Down', 'Down', 'Down', 'Down']) {
    await press(`Arrow${key}`)
    seen.push(words())
  }
  expect(seen).toEqual(['three', 'two', 'one', 'one', 'two', 'three', '', ''])
  // The box's draft follows, for a chat left in between.
  expect(onTextChange.mock.calls.map(([text]) => text)).toEqual([
    'three',
    'two',
    'one',
    'two',
    'three',
    '',
  ])
})

it('leaves what the person wrote alone, a changed recall too', async () => {
  await render({ sent: three })
  await type('mine')
  await press('ArrowUp')
  expect(words()).toBe('mine')

  await act(async () => editor().commands.clearContent(true))
  await press('ArrowUp')
  await type('!')
  await press('ArrowUp')
  expect(words()).toBe('three!')
})

it('goes on from a long one only at its first line', async () => {
  await render({ sent: chat(user('1', 'one'), user('2', 'a\nb')) })
  await press('ArrowUp')
  await press('ArrowUp')
  expect(words()).toBe('a\nb')
  await act(async () => editor().commands.setTextSelection(1))
  await press('ArrowUp')
  expect(words()).toBe('one')
})

it('takes the waiting ones first, and only them', async () => {
  const queuedForEdit = [{ id: 'q', text: 'waits', attachments: [] }]
  await render({ sent: three, queuedForEdit, onEditQueued: vi.fn() })
  await press('ArrowUp')
  await press('ArrowUp')
  expect(words()).toBe('waits')
})

it('sends a recalled one as a new message, and says what stayed behind', async () => {
  const file = { name: 'a.txt', size: 1, type: 'text/plain' }
  const attachments = [
    { ...file, id: 'a', attachmentId: 'a' },
    { ...file, id: 'b', attachmentId: 'b' },
    // `@notes.md` in the words: it comes back with them.
    { ...file, id: 'mention-notes.md', type: 'text/x-file-mention' },
  ]
  await render({ sent: chat(user('1', 'read these', { attachments })) })
  await press('ArrowUp')
  expect(document.body.textContent).toContain("2 files weren't brought along.")
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledWith({ text: 'read these', attachments: [] })
  expect(document.body.textContent).not.toContain('brought along')
})

it('waits for what waits elsewhere, and still walks once it does', async () => {
  await render({ sent: { ...three!, waits: true } })
  await press('ArrowUp')
  expect(words()).toBe('')
  await render({ sent: three })
  await press('ArrowUp')
  // Queued from this window, after the first press.
  const queuedForEdit = [{ id: 'q', text: 'waits', attachments: [] }]
  await render({
    sent: { ...three!, waits: true },
    queuedForEdit,
    onEditQueued: vi.fn(),
  })
  await press('ArrowUp')
  expect(words()).toBe('two')
  await press('ArrowDown')
  await press('ArrowDown')
  expect(words()).toBe('')
  await press('ArrowUp')
  expect(words()).toBe('waits')
})

it('leaves a deleted draft one undo away', async () => {
  await render({ sent: three })
  await type('a long thought')
  await act(async () => editor().commands.clearContent(true))
  await press('ArrowUp')
  expect(words()).toBe('three')
  await act(async () => void editor().commands.undo())
  await act(async () => void editor().commands.undo())
  expect(words()).toBe('a long thought')
})

it('opens no menu on a recalled command, only once it is edited', async () => {
  await render({
    sent: chat(user('1', 'one'), user('2', '/comp')),
    harness: 'claude-code',
  })
  const menu = () => document.querySelector('[data-composer-menu]')
  await press('ArrowUp')
  expect(words()).toBe('/comp')
  expect(menu()).toBeNull()
  await press('ArrowUp')
  expect(words()).toBe('one')
  await press('ArrowDown')
  await type('a')
  expect(menu()).not.toBeNull()
})

it('takes the line about files away with the words', async () => {
  const file = { name: 'a.txt', size: 1, type: 'text/plain' }
  const attachments = [{ ...file, id: 'a', attachmentId: 'a' }]
  await render({
    sent: chat(user('1', 'read this file please', { attachments })),
  })
  await press('ArrowUp')
  await type(' now')
  expect(document.body.textContent).toContain('brought along')
  await act(async () => editor().commands.selectAll())
  await type('something else')
  expect(document.body.textContent).not.toContain('brought along')
})

it('looks through pages without a message of the person', async () => {
  const loadEarlier = vi.fn()
  const nothing = { prompts: () => [], waits: false, loadEarlier }
  await render({ sent: nothing })
  await press('ArrowUp')
  await render({ sent: { ...nothing, loadingEarlier: true } })
  await render({ sent: { ...nothing, loadingEarlier: false } })
  expect(loadEarlier).toHaveBeenCalledTimes(2)
  await render({ sent: { ...nothing, loadingEarlier: true } })
  await render({ sent: three })
  expect(words()).toBe('three')
})

it('stops at a page that could not be read', async () => {
  const loadEarlier = vi.fn()
  const nothing = { prompts: () => [], waits: false, loadEarlier }
  await render({ sent: nothing })
  await press('ArrowUp')
  await render({ sent: { ...nothing, loadingEarlier: true } })
  await render({ sent: { ...nothing, earlierFailed: true } })
  expect(loadEarlier).toHaveBeenCalledOnce()
})

it('loads what came before, and shows it to who still waits', async () => {
  const loadEarlier = vi.fn()
  const now = chat(user('2', 'two'))!
  await render({ sent: { ...now, loadEarlier } })
  await press('ArrowUp')
  await press('ArrowUp')
  expect(loadEarlier).toHaveBeenCalledOnce()
  await render({ sent: { ...now, loadEarlier, loadingEarlier: true } })
  await render({ sent: chat(user('1', 'one'), user('2', 'two')) })
  expect(words()).toBe('one')
})

it('drops a wait for older ones once the box holds other words', async () => {
  const loadEarlier = vi.fn()
  const nothing = { prompts: () => [], waits: false, loadEarlier }
  await render({ sent: nothing })
  await press('ArrowUp')
  await render({ sent: { ...nothing, loadingEarlier: true } })
  await type('mine')
  await press('Enter')
  await render({ sent: three })
  // The box is empty again, but not for that ↑.
  expect(onSubmit).toHaveBeenCalledOnce()
  expect(words()).toBe('')
})

it('holds only what the person typed', () => {
  expect(
    sentPrompts([
      user('1', 'same'),
      user('2', 'woke by a schedule', { notification: true }),
      user('3', 'from another chat', { reaction: true }),
      user('4', 'a task', { spawn: true }),
      user('5', 'try again', { validation: true }),
      user('6', '/compact', { command: true }),
      user('7', '  '),
      user('9', '(attachments only)'),
      // Another harness runs it as a message.
      user('10', '/compact keep the plan'),
      user('11', handoffMessage('All done.', { sessionId: 'c' })),
      user('8', 'same'),
    ]),
  ).toEqual([{ id: '8', text: 'same', files: 0 }])
})
