// @vitest-environment jsdom
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { SkillEntry } from '@/lib/backend/directory-prompts'
import { claudeCodePermissions } from '@/lib/chat-permissions'
import { insertIntoComposer } from '@/lib/composer-insert'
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
  expect(onTextChange).toHaveBeenLastCalledWith('see it here')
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
  expect(onTextChange).toHaveBeenLastCalledWith('use @fn(engine::echo) ')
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
  expect(onTextChange).toHaveBeenLastCalledWith(['mine', ...lines].join('\n'))
})

it.each([
  ['pears', '- 5', 'pears - 5 '],
  ['pears', '- milk\n- bread', 'pears\n - milk\n- bread '],
  [' ', '- 5', ' \n- 5 '],
])('to %j a page adds %j behind it', async (initialText, text, all) => {
  await render({ initialText })
  await act(async () => insertIntoComposer(text, { inline: true }))
  expect(onTextChange).toHaveBeenLastCalledWith(all)
})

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
  expect(onTextChange).toHaveBeenLastCalledWith('a pick')
})

it("shows Claude Code's own mode in place of iii's", async () => {
  await render()
  expect(button('approval mode')).not.toBeNull()
  await render({
    permissionNote: claudeCodePermissions('bypassPermissions', null),
  })
  expect(button('approval mode')).toBeNull()
  expect(
    document.querySelector('[aria-label^="Permissions: Skips prompts"]'),
  ).not.toBeNull()
})

it('a phone asked for the folder opens its settings, not the permissions', async () => {
  phone = true
  const folder = {
    showWorkingDir: true,
    workingDir: '/work/repo',
    folderRow: false,
  }
  await render(folder)
  await click('Permissions: Manual')
  // A pick closes the sheet.
  await act(async () =>
    document.querySelector<HTMLElement>('input[value="auto"]')?.click(),
  )
  await render({ ...folder, folderRequest: { seq: 1, part: 'folder' } })
  expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
    'Working directory',
  )
})
