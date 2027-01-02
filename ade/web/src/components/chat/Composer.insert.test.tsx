// @vitest-environment jsdom
import { $getSelection, type LexicalEditor } from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  attachToChat,
  attachToComposer,
  claimHeldFiles,
  insertIntoComposer,
} from '@/lib/composer-insert'
import type { Attachment } from '@/types/chat'
import { Composer } from './Composer'

/** Text another page puts into a draft. */

const plan: Attachment = {
  id: 'a1',
  name: 'plan.txt',
  type: 'text/plain',
  size: 1,
}

let root: Root
const onSubmit = vi.fn()
const onAttachmentsChange = vi.fn()
const onTextChange = vi.fn()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // jsdom has no layout; the editor asks where the caret is after text is put in.
  Range.prototype.getBoundingClientRect ??= () => new DOMRect()
  for (const spy of [onSubmit, onAttachmentsChange, onTextChange]) {
    spy.mockReset()
  }
  // jsdom has no layout, and an editor with the focus asks where its caret is.
  Object.assign(Range.prototype, { getBoundingClientRect: () => new DOMRect() })
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const render = (props: Partial<React.ComponentProps<typeof Composer>> = {}) =>
  act(async () =>
    root.render(
      <Composer
        model="openai::gpt-6-astra"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={vi.fn()}
        onThinkingLevelChange={vi.fn()}
        onPermissionModeChange={vi.fn()}
        onSubmit={onSubmit}
        onTextChange={onTextChange}
        onAttachmentsChange={onAttachmentsChange}
        {...props}
      />,
    ),
  )
const editor = () =>
  document.querySelector<HTMLElement>('[contenteditable="true"]')?.textContent
const later = () => new Promise((resolve) => setTimeout(resolve, 20))
const insert = (text: string, options?: { submit?: boolean }) =>
  act(async () => {
    insertIntoComposer(text, options)
    await later()
  })
const answer = (text: string) => ({ text, attachments: [] })

it('keeps the file when a page inserts text', async () => {
  await render({ initialAttachments: [plan] })
  await insert('look at `ade::status`')
  expect(editor()).toContain('plan.txt')
  expect(editor()).toContain('look at `ade::status`')
  expect(onAttachmentsChange).not.toHaveBeenCalled()
  expect(onSubmit).not.toHaveBeenCalled()
})

it('knows of text inserted before anybody was in the editor', async () => {
  await render()
  await insert('look at this')
  expect(onTextChange).toHaveBeenLastCalledWith('look at this', undefined)
})

// Prevents: a draft saved without the places of its files.
it('says where the files stand in the text it reports', async () => {
  await render({
    initialText: 'compare  with that',
    initialAttachments: [{ ...plan, offset: 8 }],
  })
  await insert('please')
  const [text, places] = onTextChange.mock.lastCall ?? []
  expect(text).toContain('please')
  expect(text.slice(0, places.get('a1'))).toMatch(/compare $/)
})

it('sends an answer once, on its own, and leaves the file in the draft', async () => {
  await render({ initialAttachments: [plan] })
  await insert('Tree: Pear', { submit: true })
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith(answer('Tree: Pear'))
  expect(editor()).toContain('plan.txt')
  expect(editor()).not.toContain('Tree: Pear')
  expect(onAttachmentsChange).not.toHaveBeenCalled()
})

it.each(['', '- ', 'half a thought'])(
  'sends an answer once and leaves the draft %j as it is',
  async (initialText) => {
    await render({ initialText })
    const before = editor()
    await insert('Tree: Pear', { submit: true })
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith(answer('Tree: Pear'))
    expect(editor()).toBe(before)
  },
)

it('sends two answers in a row, and not what a page put in between', async () => {
  await render()
  await act(async () => {
    insertIntoComposer('one', { submit: true })
    insertIntoComposer('look at this')
    insertIntoComposer('two', { submit: true })
    await later()
  })
  expect(onSubmit.mock.calls).toEqual([[answer('one')], [answer('two')]])
  expect(editor()).toBe('look at this')
})

it('answers wait for a chat that cannot send yet, in order', async () => {
  await render({ submitBlocked: true })
  await insert('one', { submit: true })
  await insert('two', { submit: true })
  expect(editor()).toBe('one')
  expect(onSubmit).not.toHaveBeenCalled()
  await render()
  expect(onSubmit.mock.calls).toEqual([[answer('one')], [answer('two')]])
  await render({ submitBlocked: true })
  await render()
  expect(onSubmit).toHaveBeenCalledTimes(2)
})

it('a waiting answer goes out as it was given', async () => {
  await render({ submitBlocked: true })
  await insert('* a\n1. b\n1. c', { submit: true })
  await render()
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith(answer('* a\n1. b\n1. c'))
})

/** What a terminal page hands over: the line above, the output in a fence. */
const fromTerminal = (output: string, fence = '```') =>
  `From the terminal "dev":\n\n${fence}\n${output}\n${fence}\n`
const SHORT = fromTerminal('$ make\nerror: no rule')
const TRICKY = fromTerminal(
  [
    '$ cat notes.md',
    '# Build',
    '* clean',
    '1. make',
    '    indented',
    '\ttabbed',
    '```',
    '… 1,200 more lines',
  ].join('\n'),
  '````',
)

const field = () =>
  document.querySelector('[contenteditable="true"]') as HTMLElement & {
    __lexicalEditor: LexicalEditor
  }
const draft = (): string => onTextChange.mock.lastCall?.[0]
const press = (key: string, init: KeyboardEventInit = {}) =>
  act(async () => {
    field().dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        bubbles: true,
        cancelable: true,
        ...init,
      }),
    )
    await later()
  })
/** Where the insert left the caret. */
const typeOn = (text: string) =>
  act(async () => {
    field().__lexicalEditor.update(() => $getSelection()?.insertText(text))
    await later()
  })

describe.each([
  ['short', SHORT],
  ['tricky', TRICKY],
])('%s output from a terminal', (_name, output) => {
  it.each([
    ['', ''],
    ['mine', 'mine\n'],
    ['- one', '- one\n\n'],
  ])(
    'goes below the draft %j and is sent as it is',
    async (initialText, above) => {
      await render({ initialText })
      await insert(output)
      expect(draft()).toBe(above + output)
      expect(onSubmit).not.toHaveBeenCalled()
      await press('Enter', { code: 'Enter', keyCode: 13 })
      // A message has no line breaks around it.
      expect(onSubmit).toHaveBeenCalledExactlyOnceWith(
        answer((above + output).trimEnd()),
      )
    },
  )

  it('is typed on below', async () => {
    await render()
    await insert(output)
    await typeOn('next')
    expect(draft()).toBe(`${output}next`)
  })

  it('goes again with one undo and leaves the draft', async () => {
    await render({ initialText: 'mine' })
    await insert(output)
    expect(draft()).toContain(output)
    await press('z', { ctrlKey: true })
    expect(draft()).toBe('mine')
  })
})

it('puts a second output from a terminal below the first', async () => {
  await render()
  await insert(SHORT)
  await insert(TRICKY)
  expect(draft().slice(0, SHORT.length)).toBe(SHORT)
  // The classic box leaves a blank line between them.
  expect(draft().slice(SHORT.length).trimStart()).toBe(TRICKY)
  expect(onSubmit).not.toHaveBeenCalled()
})

it.each([
  ['text', 'a trace', () => insertIntoComposer('a trace', { focus: false })],
  [
    'a file',
    'log.txt',
    () =>
      attachToComposer([new File(['x'], 'log.txt', { type: 'text/plain' })]),
  ],
])(
  'takes %s and leaves the caret in a window over the chat',
  async (_kind, shown, put) => {
    await render()
    // The caret has been in the editor before.
    await insert('hello')
    const over = document.body.appendChild(document.createElement('div'))
    over.setAttribute('role', 'dialog')
    const field = over.appendChild(document.createElement('input'))
    field.focus()
    const selection = window.getSelection()
    selection?.removeAllRanges()
    await act(async () => {
      put()
      await later()
    })
    expect(editor()).toContain(shown)
    expect(document.activeElement).toBe(field)
    expect(
      document
        .querySelector('[contenteditable="true"]')
        ?.contains(selection?.anchorNode ?? null),
    ).toBe(false)
  },
)

it('tells two files of one name apart, and takes the name they are kept under', async () => {
  await render()
  const shot = () => new File(['x'], 'image.png', { type: 'image/png' })
  await act(async () => {
    attachToComposer([shot()])
    await later()
  })
  await act(async () => {
    attachToComposer([shot()])
    await later()
  })
  const [chips] = onAttachmentsChange.mock.lastCall as [Attachment[]]
  expect(chips.map(({ name }) => name)).toEqual(['image.png', 'image-2.png'])
  expect(editor()).toMatch(/image\.png.*image-2\.png/)
  // The chat already had an `image-2.png`.
  const synced = { ...chips[1], attachmentId: 'a_2', name: 'image-3.png' }
  await render({ syncedAttachments: [chips[0], synced] })
  expect(editor()).toMatch(/image\.png.*image-3\.png/)
})

it('leaves files for its chat to a composer somebody sees', async () => {
  const tab = document.body.firstElementChild as HTMLElement
  const drop = (name: string) => attachToChat('chat-1', [new File(['x'], name)])
  tab.setAttribute('inert', '')
  await render({ sessionId: 'chat-1', externalInput: true })
  expect(drop('behind.txt')).toBe(false)
  await act(later)
  expect(onAttachmentsChange).not.toHaveBeenCalled()
  expect(claimHeldFiles('chat-1')).toHaveLength(1)
  tab.removeAttribute('inert')
  await act(async () => {
    expect(drop('seen.txt')).toBe(true)
    await later()
  })
  expect(editor()).toContain('seen.txt')
  expect(editor()).not.toContain('behind.txt')
})
