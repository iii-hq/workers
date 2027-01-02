// @vitest-environment jsdom
import { type LexicalEditor, UNDO_COMMAND } from 'lexical'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { insertIntoComposer } from '@/lib/composer-insert'
import { Composer } from './Composer'

/** What is in the box once a message left it, sent or put back in the queue. */

let root: Root
const onSubmit = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // Lexical measures the caret; jsdom has no layout.
  Object.assign(Range.prototype, { getBoundingClientRect: () => new DOMRect() })
  onSubmit.mockReset()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const run = (what: () => unknown) =>
  act(async () => {
    what()
    await new Promise((resolve) => setTimeout(resolve, 20))
  })
const open = (props: Partial<ComponentProps<typeof Composer>> = {}) =>
  run(() =>
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        composerId="box"
        externalInput
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        {...props}
      />,
    ),
  )
const field = () =>
  document.querySelector<HTMLElement & { __lexicalEditor: LexicalEditor }>(
    '[contenteditable="true"]',
  )
const write = (text: string) =>
  insertIntoComposer(text, { inline: true, composerId: 'box' })
const KEYS = { Enter: 13, ArrowUp: 38, ArrowDown: 40 }
const strike = (key: keyof typeof KEYS) =>
  field()?.dispatchEvent(
    new KeyboardEvent('keydown', {
      key,
      keyCode: KEYS[key],
      bubbles: true,
      cancelable: true,
    }),
  )
const undo = () =>
  run(() => field()?.__lexicalEditor.dispatchCommand(UNDO_COMMAND, undefined))

// Prevents: a queued message that is sent a second time, as a new one.
it('has nothing of a queued message after an undo', async () => {
  await open({
    queuedForEdit: [{ id: 'q', text: 'Queued', attachments: [] }],
    onReserveQueued: async () => true,
    onEditQueued: vi.fn(),
  })
  await run(() => strike('ArrowUp'))
  expect(field()?.textContent).toBe('Queued')
  await run(() => strike('ArrowDown'))
  await undo()
  expect(field()?.textContent).toBe('')
})

it('has nothing of a sent message after an undo', async () => {
  await open()
  await run(() => write('Tell Tom'))
  await run(() => strike('Enter'))
  expect(onSubmit).toHaveBeenCalledOnce()
  await undo()
  expect(field()?.textContent).toBe('')
})

// Prevents: words that are gone, or that nobody can send.
it.each(['and Ann', 'Tell Tom'])(
  'keeps what comes in right behind a send: %s',
  async (next) => {
    await open()
    await run(() => write('Tell Tom'))
    await run(() => {
      strike('Enter')
      write(next)
    })
    await run(() => strike('Enter'))
    const sent = onSubmit.mock.calls.map(([message]) => message.text)
    expect(sent).toEqual(['Tell Tom', next])
  },
)
