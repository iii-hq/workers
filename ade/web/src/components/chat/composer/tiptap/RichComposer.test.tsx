// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import {
  attachToChat,
  attachToComposer,
  insertIntoComposer,
} from '@/lib/composer-insert'
import {
  getMentionRuntime,
  type MentionRuntime,
  setMentionRuntime,
} from '@/lib/mentions/runtime'
import { expandSlashInvocations } from '@/lib/slash-commands'
import type { Attachment } from '@/types/chat'
import { RichComposerFromProps } from './like-classic/props.fixture'

/** What the classic composer's own tests, run here too, do not cover. */

const skills = vi.hoisted(() => vi.fn())
vi.mock('@/lib/backend/directory-prompts', async (original) => ({
  ...(await original<object>()),
  listSkills: skills,
}))
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({}),
}))
const stored = vi.hoisted(() => vi.fn())
vi.mock('@/lib/attachments/prompt-clipboard', async (original) => ({
  ...(await original<object>()),
  promptClipboardEntries: stored,
}))
const readFiles = vi.hoisted(() => vi.fn())
vi.mock('@/lib/attachments/from-files', async (original) => ({
  ...(await original<object>()),
  attachmentsFromFiles: readFiles,
}))

type Props = ComponentProps<typeof RichComposerFromProps>
let root: Root
let phone = false
const onSubmit = vi.fn()
const onTextChange = vi.fn()
const onAttachmentsChange = vi.fn()
const providers = vi.fn(async () => [])
const ownRuntime = getMentionRuntime()

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: phone,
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
  phone = false
  vi.clearAllMocks()
  skills.mockResolvedValue([])
  readFiles.mockImplementation(async (files: File[]) => files.map(asRead))
  setMentionRuntime({
    listProviders: providers,
    search: async () => [],
    get: async () => null,
  } as MentionRuntime)
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  setMentionRuntime(ownRuntime)
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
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
          onAttachmentsChange={onAttachmentsChange}
          {...props}
        />
      </TooltipProvider>,
    ),
  )
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () =>
  (field() as unknown as { editor: import('@tiptap/core').Editor }).editor
const type = (text: string) =>
  act(async () => {
    editor().view.focus()
    for (const char of text) {
      editor().view.dispatch(editor().state.tr.insertText(char))
    }
  })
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
  })
const button = (label: string) =>
  document.querySelector<HTMLElement>(`[aria-label="${label}"]`)!
const click = (label: string) => act(async () => button(label).click())
const rows = () =>
  [...document.querySelectorAll('[data-composer-menu] [role="option"]')].map(
    (row) => row.textContent,
  )
const active = () =>
  document.querySelector('[data-composer-menu] [aria-selected="true"]')
    ?.textContent

const plan: Attachment = {
  id: 'stored',
  name: 'plan.txt',
  type: 'text/plain',
  size: 1,
}
const paste = (words: string, offset?: number) =>
  act(async () => {
    const entry = JSON.stringify({
      v: 1,
      token: 't',
      attachments: [{ name: 'plan.txt', type: 'text/plain', offset }],
    })
    const event = Object.assign(
      new Event('paste', { bubbles: true, cancelable: true }),
      {
        clipboardData: {
          files: [],
          getData: (kind: string) =>
            kind === 'text/plain' ? words : kind.includes('html') ? '' : entry,
        },
      },
    )
    field().dispatchEvent(event)
  })

const asRead = ({ name, type, size }: File): Attachment => ({
  id: name,
  name,
  type,
  size,
})
const picture = (name: string) => new File(['x'], name, { type: 'image/png' })
/** A file dropped, pasted or handed over by a page. */
const add = (name: string) => act(async () => attachToComposer([picture(name)]))
const chips = () =>
  [...document.querySelectorAll('[data-attachment-node]')].map((chip) =>
    chip.getAttribute('data-attachment-node'),
  )
/** An input method starts a word, or is done with it. */
const compose = (step: 'start' | 'end') =>
  act(async () => {
    field().dispatchEvent(
      new CompositionEvent(`composition${step}`, { bubbles: true }),
    )
  })

it('leaves a press to the pickers, and to a phone its caret', async () => {
  const press = (target: Element) => {
    const event = new Event('pointerdown', { bubbles: true, cancelable: true })
    target.dispatchEvent(event)
    return event.defaultPrevented
  }
  await render()
  expect(press(button('send message'))).toBe(false)
  phone = true
  await act(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await render()
  expect(press(button('send message'))).toBe(true)
  await render({ compact: true })
  expect(press(button('send message'))).toBe(true)
  expect(press(button('attach files, model and settings'))).toBe(true)
})

it('keeps the editor when a side chat changes its layout', async () => {
  phone = true
  await render({ compact: true })
  await type('half a thought')
  const before = field()
  await render({ compact: false })
  expect(field()).toBe(before)
})

it.each([
  ['with words', 'see it here', 4, 'see it here'],
  ['alone', '', undefined, ''],
])(
  'holds a send until the pasted files are here, %s',
  async (_, words, offset, text) => {
    let arrive = (_: Attachment[]) => {}
    stored.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
    await render(words ? {} : { initialText: 'look' })
    await paste(words, offset)
    await click('send message')
    expect(onSubmit).not.toHaveBeenCalled()
    expect(document.querySelector('[role="alert"]')).not.toBeNull()
    await act(async () => arrive([plan]))
    expect(onSubmit).toHaveBeenCalledTimes(1)
    const [sent] = onSubmit.mock.lastCall!
    expect(sent.text).toBe(text || 'look')
    expect(sent.attachments).toHaveLength(1)
    expect(document.querySelector('[role="alert"]')).toBeNull()
    await type('next')
    await click('send message')
    expect(onSubmit).toHaveBeenLastCalledWith({ text: 'next', attachments: [] })
  },
)

it('does not send when a pasted file is too big to attach', async () => {
  let arrive = (_: Attachment[]) => {}
  stored.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
  await render({ initialText: 'look' })
  await paste('')
  await click('send message')
  await act(async () => arrive([{ ...plan, size: 10 ** 12 }]))
  expect(onSubmit).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'not attached',
  )
})

it('waits for the files of every paste, not only the first', async () => {
  const arrive: Array<(files: Attachment[]) => void> = []
  stored.mockImplementation(
    () => new Promise((resolve) => arrive.push(resolve)),
  )
  await render()
  await paste('one here ', 4)
  await paste('two here', 4)
  await click('send message')
  await act(async () => arrive[1]([plan]))
  expect(onSubmit).not.toHaveBeenCalled()
  await act(async () => arrive[0]([plan]))
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(onSubmit.mock.lastCall![0].attachments).toHaveLength(2)
})

it('does not send what was changed while its files were on their way', async () => {
  let arrive = (_: Attachment[]) => {}
  stored.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
  await render()
  await paste('see it here', 4)
  await click('send message')
  await type(' and more')
  await act(async () => arrive([plan]))
  expect(onSubmit).not.toHaveBeenCalled()
})

it('says that a pasted file is gone instead of sending without it', async () => {
  let arrive = (_: null[]) => {}
  stored.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
  await render()
  await paste('see it here', 4)
  await click('send message')
  await act(async () => arrive([null]))
  expect(onSubmit).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'gone',
  )
  await click('send message')
  expect(onSubmit).toHaveBeenCalledWith({
    text: 'see it here',
    attachments: [],
  })
})

it.each([
  ['> quoted ', '\nmy answer', '> quoted \n\nmy answer'],
  ['- one ', 'two\n- three\n\nafter', '- one two\n- three\n\nafter'],
  ['1. a\n   more ', 'here\n2. b', '1. a\n   more here\n2. b'],
  ['so **very** bold\n\n# Head ', 'line', 'so **very** bold\n\n# Head line'],
  ['```\ncode\n```\nand ', 'this', '```\ncode\n```\nand this'],
])(
  'pastes a prompt whole, with its file after %j',
  async (before, after, text) => {
    stored.mockResolvedValue([plan])
    await render()
    await paste(before + after, before.length)
    await click('send message')
    expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
      text,
      attachments: [expect.objectContaining({ offset: before.length })],
    })
  },
)

it('takes the place of a pasted file out when the file is gone', async () => {
  stored.mockResolvedValue([null])
  await render()
  await paste('see it here', 4)
  let chips = 0
  editor().state.doc.descendants((node) => {
    if (node.type.name === 'composer-attachment') chips += 1
  })
  expect(chips).toBe(0)
  expect(onTextChange.mock.lastCall?.[0]).toBe('see it here')
})

it('takes files that were dropped on its chat before it was open', async () => {
  expect(attachToChat('closed-chat', [picture('a.png')])).toBe(false)
  await render({ sessionId: 'closed-chat' })
  expect(chips()).toEqual(['a.png'])
})

it('puts a file in once the word of an input method is done', async () => {
  await render({ initialText: 'にほ' })
  await compose('start')
  await add('a.png')
  expect(chips()).toEqual([])
  expect(onAttachmentsChange).not.toHaveBeenCalled()
  await compose('end')
  expect(chips()).toEqual(['a.png'])
  expect(onTextChange).toHaveBeenLastCalledWith(
    'にほ ',
    new Map([['a.png', 2]]),
  )
})

it('takes the files of a pasted prompt in after the word too', async () => {
  let arrive = (_: Attachment[]) => {}
  stored.mockReturnValue(new Promise((resolve) => (arrive = resolve)))
  await render({ initialText: 'にほ' })
  await paste('')
  await compose('start')
  await act(async () => arrive([plan]))
  expect(chips()).toEqual([])
  await compose('end')
  expect(chips()).toEqual(['stored'])
})

/** The next file added is read only once `arrive` is called. */
function slowly() {
  let arrive = (_found: Array<Attachment | null>) => {}
  readFiles.mockReturnValueOnce(new Promise((resolve) => (arrive = resolve)))
  return (...found: Array<Attachment | null>) => act(async () => arrive(found))
}
const read = asRead(picture('a.png'))
const waiting = { submitBlocked: true, holdSubmit: true }

it('waits for its file first, and then for the chat', async () => {
  const onHeld = vi.fn()
  await render({ initialText: 'look', ...waiting, onHeld })
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  // Before the file is here: the chat must not be swapped for another one.
  expect(onHeld).toHaveBeenCalledOnce()
  await arrive(read)
  expect(onSubmit).not.toHaveBeenCalled()
  expect(button('waiting to send')).not.toBeNull()
  await render()
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: 'look',
    attachments: [expect.objectContaining({ name: 'a.png' })],
  })
})

it('does not go without its file, whatever ends first', async () => {
  await render({ initialText: 'look', ...waiting })
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  await render()
  expect(onSubmit).not.toHaveBeenCalled()
  await arrive(null)
  expect(onSubmit).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'A file is gone',
  )
  await render(waiting)
  await render()
  expect(onSubmit).not.toHaveBeenCalled()
})

it('does not go alone later when a file added after the Enter is gone', async () => {
  await render({ initialText: 'look', ...waiting })
  await click('send message')
  const arrive = slowly()
  await add('a.png')
  await render()
  expect(onSubmit).not.toHaveBeenCalled()
  await arrive(null)
  await render(waiting)
  await render()
  expect(onSubmit).not.toHaveBeenCalled()
  expect(field().textContent).toContain('look')
})

it('is off too when that file is gone before the chat can send', async () => {
  await render({ initialText: 'look', ...waiting })
  await click('send message')
  const arrive = slowly()
  await add('a.png')
  await arrive(null)
  expect(button('waiting to send')).toBeNull()
  await render()
  expect(onSubmit).not.toHaveBeenCalled()
  expect(field().textContent).toContain('look')
})

it('leaves the permission mode to an agent with a rule of its own', async () => {
  const fold = () => document.querySelector('[data-fold="permissions"]')
  const agent = (view: object) => ({
    agentOptions: {
      view: { rev: 1, options: [], asks: false, ...view },
      error: null,
      refresh: vi.fn(),
      pick: vi.fn(),
      reset: vi.fn(),
    } as unknown as Props['agentOptions'],
  })
  await render(agent({}))
  expect(fold()).not.toBeNull()
  await render(agent({ asks: true }))
  expect(fold()).toBeNull()
})

it('is off with a Stop, but not one that is sent while it stops', async () => {
  await render({ initialText: 'look' })
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  await render({ stopping: true })
  await arrive(read)
  await render()
  expect(onSubmit).not.toHaveBeenCalled()
  expect(field().textContent).toContain('look')

  await render({ stopping: true, ...waiting })
  await click('send message')
  await render()
  expect(onSubmit).toHaveBeenCalledOnce()
})

it('is off when another file is taken out meanwhile', async () => {
  await render({ initialText: 'look' })
  await add('a.png')
  const arrive = slowly()
  await add('b.png')
  await click('send message')
  await act(async () => {
    const { state, view } = editor()
    state.doc.descendants((node, at) => {
      if (node.attrs.id !== 'a.png') return
      view.dispatch(state.tr.delete(at, at + node.nodeSize))
    })
  })
  expect(chips()).toEqual([])
  await arrive(asRead(picture('b.png')))
  expect(onSubmit).not.toHaveBeenCalled()
  expect(chips()).toEqual(['b.png'])
})

it('sends files in the order they stand in, also without words', async () => {
  await render()
  await add('a.png')
  await act(async () => editor().commands.setTextSelection(1))
  await add('b.png')
  expect(chips()).toEqual(['b.png', 'a.png'])
  await click('send message')
  const [sent] = onSubmit.mock.lastCall!
  expect(sent.attachments.map(({ name }: Attachment) => name)).toEqual([
    'b.png',
    'a.png',
  ])
})

it('keeps a text of a page out of a message that is only a file', async () => {
  await render(waiting)
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  await act(async () => insertIntoComposer('the answer', { submit: true }))
  await arrive(read)
  await render()
  expect(onSubmit.mock.calls.map(([sent]) => sent.text).sort()).toEqual([
    '',
    'the answer',
  ])
})

it('is off, and said to be, when its box goes before its file is here', async () => {
  const onHeldDropped = vi.fn()
  await render({ initialText: 'look', onHeldDropped })
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  await act(async () => root.render(null))
  expect(onHeldDropped).toHaveBeenCalledExactlyOnceWith('replaced')
  await arrive(read)
  expect(onSubmit).not.toHaveBeenCalled()
})

it('says that it is off when the chat stops while its file is read', async () => {
  const onHeldDropped = vi.fn()
  await render({ initialText: 'look', onHeldDropped })
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  await render({ submitBlocked: true, onHeldDropped })
  expect(onHeldDropped).toHaveBeenCalledExactlyOnceWith('blocked')
  await arrive(read)
  await render({ onHeldDropped })
  expect(onSubmit).not.toHaveBeenCalled()
})

it('keeps an edit that waits for its file when its message has gone', async () => {
  const onEditQueued = vi.fn()
  const queue = {
    onEditQueued,
    queuedForEdit: [{ id: 'q1', text: 'the queued one', attachments: [] }],
  }
  await render(queue)
  await press('ArrowUp')
  await type('!')
  const arrive = slowly()
  await add('a.png')
  await click('send message')
  await render({ ...queue, queuedForEdit: [] })
  expect(onEditQueued).toHaveBeenCalledExactlyOnceWith('q1', {
    text: expect.stringContaining('!'),
    attachments: [],
  })
  await arrive(read)
  expect(onSubmit).not.toHaveBeenCalled()
})

it.each([
  ['the word is done', () => compose('end')],
  ['it took too long', (stop: () => void) => act(async () => stop())],
])('holds a send for a file that waits until %s', async (_until, end) => {
  const limit = new AbortController()
  vi.spyOn(AbortSignal, 'timeout').mockReturnValue(limit.signal)
  await render({ initialText: 'にほ' })
  await compose('start')
  await add('a.png')
  await click('send message')
  expect(onSubmit).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alert"]')).not.toBeNull()
  await end(() => limit.abort())
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: 'にほ',
    attachments: [expect.objectContaining({ name: 'a.png' })],
  })
  await type('next')
  await click('send message')
  expect(onSubmit).toHaveBeenLastCalledWith({ text: 'next', attachments: [] })
})

it('puts a file in and sends when it cannot wait for the word', async () => {
  vi.spyOn(AbortSignal, 'timeout').mockImplementation(() => {
    throw new Error('no timer')
  })
  await render({ initialText: 'look' })
  await compose('start')
  await add('a.png')
  expect(chips()).toEqual(['a.png'])
  await click('send message')
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(onSubmit.mock.lastCall![0].attachments).toHaveLength(1)
})

it('goes out with the finished word when it was sent in the middle of it', async () => {
  await render({ initialText: 'にほ' })
  await compose('start')
  await add('a.png')
  await click('send message')
  await act(async () => {
    editor().view.dispatch(editor().state.tr.insertText('日本', 1, 3))
  })
  expect(onSubmit).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alert"]')).not.toBeNull()
  await compose('end')
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: '日本',
    attachments: [expect.objectContaining({ name: 'a.png' })],
  })
})

it('stores a file again that an undo brings back', async () => {
  const file = new File(['abc'], 'shot.png', { type: 'image/png' })
  const shot = {
    ...plan,
    id: 'shot',
    name: 'shot.png',
    type: 'image/png',
    file,
  }
  await render({
    initialText: 'look',
    initialAttachments: [{ ...shot, attachmentId: 'a_shot' }],
  })
  await act(async () => {
    const { state, view } = editor()
    state.doc.descendants((node, pos) => {
      if (node.type.name === 'composer-attachment') {
        view.dispatch(state.tr.delete(pos, pos + node.nodeSize))
      }
    })
  })
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([], { reason: 'remove' })
  await act(async () => void editor().commands.undo())
  expect(chips()).toEqual(['shot'])
  // Taking it out released its stored copy: the old id points at nothing.
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([shot], {
    reason: 'attach',
  })
})

it('keeps files in the order they were added, and a send for all', async () => {
  const done: Array<() => void> = []
  readFiles.mockImplementation(
    (files: File[]) =>
      new Promise((resolve) => done.push(() => resolve(files.map(asRead)))),
  )
  await render({ initialText: 'look' })
  await add('a.png')
  await add('b.png')
  await click('send message')
  await act(async () => done[1]())
  expect(chips()).toEqual([])
  expect(onSubmit).not.toHaveBeenCalled()
  await act(async () => done[0]())
  expect(onSubmit).toHaveBeenCalledTimes(1)
  const { attachments } = onSubmit.mock.lastCall![0]
  expect(attachments.map((file: Attachment) => file.name)).toEqual([
    'a.png',
    'b.png',
  ])
})

it('keeps the order of files that wait for the same word', async () => {
  await render({ initialText: 'にほ' })
  await compose('start')
  await add('a.png')
  await add('b.png')
  await compose('end')
  expect(chips()).toEqual(['a.png', 'b.png'])
})

it('says that a file cannot be read, and holds up nothing after it', async () => {
  let fail = () => {}
  readFiles.mockReturnValueOnce(
    new Promise((_, reject) => (fail = () => reject(new Error('unreadable')))),
  )
  await render({ initialText: 'look' })
  await add('a.png')
  await click('send message')
  await act(async () => fail())
  expect(onSubmit).not.toHaveBeenCalled()
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'gone',
  )
  await add('b.png')
  expect(chips()).toEqual(['b.png'])
  await click('send message')
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(onSubmit.mock.lastCall![0].attachments).toHaveLength(1)
})

it('leaves a file that waits to its own chat when another is opened', async () => {
  await render({ initialText: 'にほ' })
  await compose('start')
  await add('a.png')
  await act(async () => root.render(null))
  expect(onAttachmentsChange).toHaveBeenCalledExactlyOnceWith(
    [expect.objectContaining({ name: 'a.png' })],
    { reason: 'attach' },
  )
  expect(onSubmit).not.toHaveBeenCalled()
  await render({ initialText: 'another chat' })
  expect(chips()).toEqual([])
  await click('send message')
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: 'another chat',
    attachments: [],
  })
})

it('expands a skill whose list arrives after it was typed', async () => {
  let answer = (_: Array<Partial<SkillEntry>>) => {}
  skills.mockReturnValue(new Promise((resolve) => (answer = resolve)))
  await render()
  await type('/skill:late-one')
  await type(' ')
  await act(async () => answer([{ id: 'late-one', title: 'Late one' }]))
  await click('send message')
  const { text } = onSubmit.mock.lastCall![0]
  expect(await expandSlashInvocations(text, new Set(['late-one']))).toEqual([
    expect.objectContaining({ status: 'attached' }),
  ])
})

it('closes the menu with the draft it belonged to', async () => {
  await render({ functionEntries: [{ id: 'engine::echo', description: '' }] })
  await type('thanks @engine')
  expect(rows()).toHaveLength(1)
  await click('send message')
  expect(rows()).toEqual([])
  await type('/comp')
  await press('Escape')
  await press('Enter')
  await type('/')
  expect(rows().length).toBeGreaterThan(0)
})

it('picks with the chord that sends while a menu is open', async () => {
  await render({ functionEntries: [{ id: 'engine::echo', description: '' }] })
  await type('use @engine')
  await press('Enter', { ctrlKey: true, metaKey: true })
  expect(onSubmit).not.toHaveBeenCalled()
  expect(onTextChange).toHaveBeenLastCalledWith(
    'use @fn(engine::echo) ',
    undefined,
  )
})

it('goes on at the first new row after "more"', async () => {
  const functionEntries = Array.from({ length: 25 }, (_, i) => ({
    id: `demo::f${String(i).padStart(2, '0')}`,
    description: '',
  }))
  await render({ functionEntries })
  await type('@demo')
  const first = rows()
  await press('ArrowUp')
  expect(active()).toBe(first.at(-1))
  await press('Enter')
  expect(rows().length).toBeGreaterThan(first.length)
  expect(active()).toBe(rows()[first.length - 1])
})

it('asks again for the lists workers offer when a menu opens', async () => {
  providers.mockRejectedValue(new Error('not there yet'))
  await render()
  const before = providers.mock.calls.length
  await type('see @')
  expect(providers.mock.calls.length).toBeGreaterThan(before)
})

it('uses a decided send up, also when Enter was held', async () => {
  const claimDraftSend = vi.fn(() => 'hello')
  await render({
    initialText: 'hello',
    holdSubmit: true,
    submitBlocked: true,
    claimDraftSend,
  })
  await press('Enter')
  expect(claimDraftSend).not.toHaveBeenCalled()
  await render({ initialText: 'hello', claimDraftSend })
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(claimDraftSend).toHaveBeenCalledTimes(1)
})

// Prevents: the same chat in a second view, with newer words, gets the old ones.
it('says nothing of the words when only a file goes', async () => {
  await render({ initialText: 'mine', initialAttachments: [plan] })
  onTextChange.mockClear()
  await click('remove plan.txt')
  expect(onAttachmentsChange).toHaveBeenLastCalledWith([], { reason: 'remove' })
  expect(onTextChange).not.toHaveBeenCalled()
  await type('!')
  expect(onTextChange).toHaveBeenCalledOnce()
})

it('says nothing of them either when another file stays where it is', async () => {
  const other = { ...plan, id: 'other', name: 'other.txt', offset: 4 }
  await render({
    initialText: 'mine',
    initialAttachments: [other, { ...plan, offset: 4 }],
  })
  onTextChange.mockClear()
  await click('remove plan.txt')
  expect(onTextChange).not.toHaveBeenCalled()
})

it('says where a file went when the words are the same', async () => {
  await render({
    initialText: 'mine',
    initialAttachments: [{ ...plan, offset: 0 }],
  })
  onTextChange.mockClear()
  await act(async () => {
    const { state, view } = editor()
    const chip = state.doc.nodeAt(1)!
    view.dispatch(state.tr.delete(1, 2).insert(5, chip))
  })
  expect(onTextChange).toHaveBeenLastCalledWith('mine', new Map([[plan.id, 4]]))
})

it('leaves a draft that is only a file alone when a queue is browsed', async () => {
  await render({
    initialAttachments: [plan],
    onEditQueued: vi.fn(),
    queuedForEdit: [{ id: 'q', text: 'queued', attachments: [] }],
  })
  await act(async () => editor().commands.setTextSelection(3))
  await act(async () => {
    editor().view.dispatch(editor().state.tr.delete(2, 3))
  })
  await press('ArrowUp')
  expect(field().textContent).not.toContain('queued')
  expect(document.querySelector('[data-attachment-node]')).not.toBeNull()
})

it('keeps a reply whole that a page hands over line by line', async () => {
  const lines = ['', '> Side chat', '', '```js', 'a()', '', 'b()', '```', 'end']
  await render({ initialText: 'mine' })
  await act(async () => {
    for (const line of lines) insertIntoComposer(line, { focus: false })
  })
  expect(onTextChange).toHaveBeenLastCalledWith(
    ['mine', ...lines].join('\n'),
    undefined,
  )
})

it.each([
  ['pears', '- 5', 'pears - 5 '],
  ['pears', '- milk\n- bread', 'pears\n - milk\n- bread '],
  [' ', '- 5', ' \n- 5 '],
])('to %j a page adds %j behind it', async (initialText, text, all) => {
  await render({ initialText })
  await act(async () => insertIntoComposer(text, { inline: true }))
  expect(onTextChange).toHaveBeenLastCalledWith(all, undefined)
})

// `Composer.insert.test`, which runs on this box too, has the rest of it.
it.each([
  ['```', '$ make\nerror: no rule'],
  [
    '````',
    '$ cat notes.md\n# Build\n* clean\n1. make\n    indented\n\ttabbed\n```\n… 1,200 more lines',
  ],
])(
  'shows terminal output in %s as code and types on below it',
  async (fence, code) => {
    const text = `From the terminal "dev":\n\n${fence}\n${code}\n${fence}\n`
    await render({ initialText: 'mine' })
    await act(async () => insertIntoComposer(text))
    const blocks = () =>
      editor().state.doc.children.map((block) => [
        block.type.name,
        block.textContent,
      ])
    const above = [
      ['paragraph', 'mine'],
      ['paragraph', 'From the terminal "dev":'],
      ['paragraph', ''],
      ['codeBlock', code],
    ]
    expect(blocks()).toEqual([...above, ['paragraph', '']])
    await type('next')
    expect(blocks()).toEqual([...above, ['paragraph', 'next']])
    expect(onTextChange).toHaveBeenLastCalledWith(
      `mine\n${text}next`,
      undefined,
    )
    expect(onSubmit).not.toHaveBeenCalled()
  },
)

it('sends an answer alone that comes right after text for the draft', async () => {
  const waits = { submitBlocked: true, holdSubmit: true }
  await render(waits)
  await act(async () => {
    insertIntoComposer('a pick')
    insertIntoComposer('the answer', { submit: true })
  })
  await render()
  expect(onSubmit).toHaveBeenCalledExactlyOnceWith({
    text: 'the answer',
    attachments: [],
  })
  expect(onTextChange).toHaveBeenLastCalledWith('a pick', undefined)
})
