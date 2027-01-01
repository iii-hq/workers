// @vitest-environment jsdom
import type { Editor } from '@tiptap/core'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { markdownSourceKey } from '@/lib/composer-editor/markdown-source'
import { insertIntoComposer } from '@/lib/composer-insert'
import type { FileHit } from '@/lib/file-search'
import { ALL_HARNESS_CAPABILITIES } from '@/lib/harnesses'
import {
  getMentionRuntime,
  type MentionRuntime,
  setMentionRuntime,
} from '@/lib/mentions/runtime'
import type { MentionItem, MentionProvider } from '@/lib/mentions/types'
import type { PullRequestHit } from '@/lib/pull-request-search'
import type { SlashCommand } from '@/lib/slash-commands'
import { RichComposerFromProps } from './like-classic/props.fixture'

/**
 * The `/` menu in the rich composer: the cases of the classic one's
 * (`lexical/SlashCommandsPlugin.dom.test.tsx`) that the editor around it can
 * get wrong. What is listed, and in which order, is tested with the lists.
 */

const SKILLS = 'directory::skills::list'
const COMMANDS = 'harness::harnesses::commands'
const FUNCTIONS = 'engine::functions::list'
const SKILL = 'directory::skills::get'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (original) => ({
  ...(await original<object>()),
  getIiiClient: async () => ({ call }),
}))

type Props = ComponentProps<typeof RichComposerFromProps>
let root: Root
/** What each function answers; one that throws fails the call. */
let answers: Record<string, () => unknown>
let now = Date.now()
const onSubmit = vi.fn()

const skills = (...ids: string[]) => ({
  skills: ids.map((id) => ({ id, title: id, description: `about ${id}` })),
})
const commands = (...names: string[]) => ({
  commands: names.map((name) => ({ name, description: `does ${name}` })),
})
const ofWorker = (worker: string, name: string) => ({
  function_id: `${worker}::command::${name}`,
  worker_name: worker,
  metadata: { command: { name, description: `from ${worker}` } },
})
/** An answer that comes when `land` is called. */
function late(value: unknown) {
  let land = () => {}
  const answer = () =>
    new Promise((resolve) => {
      land = () => resolve(value)
    })
  return { answer, land: () => act(async () => land()) }
}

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
  // The lists are kept for the page: each test finds them old.
  now += 60_000
  vi.spyOn(Date, 'now').mockImplementation(() => now)
  onSubmit.mockReset()
  answers = {}
  call.mockReset()
  call.mockImplementation(async (fn: string) => answers[fn]?.())
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const settle = () =>
  act(async () => {
    for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0))
  })
const field = () => document.querySelector<HTMLElement>('.composer-rich')!
const editor = () => (field() as unknown as { editor: Editor }).editor
const words = () =>
  editor().state.doc.textBetween(
    0,
    editor().state.doc.content.size,
    '\n',
    '\uFFFC',
  )

const render = (
  harness?: string,
  page?: SlashCommand[],
  over?: Partial<Props>,
) =>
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
          harness={harness}
          harnessControls={{ ...ALL_HARNESS_CAPABILITIES, compact: !harness }}
          slashCommands={page}
          {...over}
        />
      </TooltipProvider>,
    ),
  )
const type = async (text: string) => {
  await act(async () => {
    editor().view.focus()
    for (const char of text) {
      if (char === '\n') editor().commands.splitBlock()
      else editor().view.dispatch(editor().state.tr.insertText(char))
    }
  })
  await settle()
}
const open = async (text: string, harness?: string, page?: SlashCommand[]) => {
  await render(harness, page)
  await type(text)
}
const press = async (key: string, init: KeyboardEventInit = {}) => {
  await act(async () => {
    field().dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        bubbles: true,
        cancelable: true,
        ...init,
      }),
    )
  })
  await settle()
}
const options = () => [
  ...document.querySelectorAll<HTMLElement>(
    '[data-composer-menu] [role="option"]',
  ),
]
const nameOf = (row: Element | null | undefined) =>
  row?.children[1]?.textContent
const rows = () => options().map(nameOf)
const highlighted = () =>
  nameOf(options().find((row) => row.getAttribute('aria-selected') === 'true'))

it('lists the page, the harness, the workers and the skills together', async () => {
  answers = {
    [SKILLS]: () => skills('review'),
    [COMMANDS]: () => commands('init', 'model'),
    [FUNCTIONS]: () => ({ functions: [ofWorker('kanban', 'standup')] }),
  }
  await open('/', 'acp-rich-all', [
    { command: '/model', description: 'pick one' },
  ])
  expect(rows()).toEqual(['model', 'init', 'standup', 'review'])
  const list = document.querySelector('[data-composer-menu] [role="listbox"]')
  expect(list?.getAttribute('aria-label')).toBe('Commands and skills')
})

// Prevents: `/compact` picked where it is only a word.
it('offers behind other words only what works there', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('please /')
  expect(rows()).toEqual(['review'])
  await act(async () => root.render(null))
  await open('please\n/')
  expect(rows()).toEqual(['review'])
  await act(async () => root.render(null))
  await open('\n/')
  expect(rows()).toEqual(['compact', 'review'])
})

// Prevents: a menu that holds Enter back, or turns a path into a skill.
it('leaves Enter to the message when nothing is what was typed', async () => {
  answers = { [SKILLS]: () => skills('template-picker') }
  await open('look in /tmp')
  expect(rows()).toEqual(['template-picker'])
  expect(highlighted()).toBeUndefined()
  expect(field().hasAttribute('aria-activedescendant')).toBe(false)
  expect(document.body.textContent).toContain('No command of this name')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('look in /tmp')

  await type('/zzz')
  expect(rows()).toEqual([])
  expect(document.body.textContent).toContain('No matching command')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('/zzz')
})

// Prevents: a menu that opens late because it draws hundreds of rows.
it('draws only the rows near the view of a long list', async () => {
  const ids = Array.from({ length: 300 }, (_, i) => `skill-${1000 + i}`)
  answers = { [SKILLS]: () => skills(...ids) }
  await open('/')
  const all = Number(options()[0].getAttribute('aria-setsize'))
  expect(all).toBeGreaterThanOrEqual(300)
  expect(options().length).toBeLessThan(50)
  // The last one is far away: it is drawn, named and picked all the same.
  await press('ArrowUp')
  const active = field().getAttribute('aria-activedescendant') ?? ''
  const row = document.getElementById(active)
  expect(row?.getAttribute('aria-posinset')).toBe(String(all))
  expect(options().length).toBeLessThan(60)
  const name = nameOf(row)
  await press('Enter')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe(`/skill:${name}`)
  // A short list is drawn whole, without counting for the reader.
  await type('/skill-1007')
  expect(options()[0].hasAttribute('aria-setsize')).toBe(false)
})

it('picks a close spelling once somebody moves to it', async () => {
  answers = { [SKILLS]: () => skills('template-picker') }
  await open('look in /tmp')
  await press('ArrowUp')
  expect(highlighted()).toBe('template-picker')
  const active = field().getAttribute('aria-activedescendant') ?? ''
  expect(document.getElementById(active)?.textContent).toContain('template')
  await press('Enter')
  expect(onSubmit).not.toHaveBeenCalled()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe(
    'look in /skill:template-picker',
  )
})

// Prevents: Enter on another command than the highlighted one.
it('keeps the highlight on its row when a list lands late', async () => {
  const { answer, land } = late(commands('init', 'login'))
  answers = { [SKILLS]: () => skills('review'), [COMMANDS]: answer }
  await open('/', 'acp-rich-late')
  expect(highlighted()).toBe('review')
  await land()
  await settle()
  expect(rows()).toEqual(['init', 'login', 'review'])
  expect(highlighted()).toBe('review')
})

it('takes no Enter for a close spelling that lands late', async () => {
  const { answer, land } = late(commands('atlas', 'template-picker'))
  answers = { [SKILLS]: () => skills(), [COMMANDS]: answer }
  await open('/tmp', 'acp-rich-slow')
  await land()
  await settle()
  expect(rows()).toEqual(['template-picker'])
  expect(highlighted()).toBeUndefined()
})

// Prevents: the command under the highlight goes away, and Enter runs another.
it('picks no other command when the highlighted one goes away', async () => {
  answers = {
    [SKILLS]: () => skills('stand-down'),
    [FUNCTIONS]: () => ({ functions: [ofWorker('kanban', 'stand')] }),
  }
  await open('/')
  await act(async () => root.render(null))
  now += 60_000
  const { answer, land } = late({ functions: [] })
  answers[FUNCTIONS] = answer
  await open('/stand')
  expect(highlighted()).toBe('stand')
  await land()
  await settle()
  expect(rows()).toEqual(['stand-down'])
  expect(highlighted()).toBeUndefined()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('/stand')
})

it('stays on the command somebody looked at when its name changes', async () => {
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () => commands('plan'),
    [FUNCTIONS]: () => ({ functions: [ofWorker('kanban', 'review')] }),
  }
  await open('/', 'acp-rich-names')
  await act(async () => root.render(null))
  now += 60_000
  const { answer, land } = late(commands('review', 'preview'))
  answers[COMMANDS] = answer
  await open('/rev', 'acp-rich-names')
  expect(highlighted()).toBe('review')
  await land()
  await settle()
  expect(highlighted()).toBe('kanban:review')
  await press('Enter')
  expect(words()).toBe('/kanban:review ')
})

// Prevents: an unsent message that changes when somebody comes back to send it.
it('opens nothing on a draft the box opened with, until it is edited', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await render(undefined, undefined, { initialText: 'look at /rev' })
  await act(async () => editor().commands.focus('end'))
  await settle()
  expect(rows()).toEqual([])
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('look at /rev')
  await type('and /rev')
  expect(rows()).toEqual(['review'])
})

it('takes the first row with Tab, also one that is only close', async () => {
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () => commands('template-picker'),
  }
  await open('/tmp', 'acp-rich-tab')
  expect(highlighted()).toBeUndefined()
  await press('Tab')
  expect(words()).toBe('/template-picker ')
})

const paste = async (text: string) => {
  await act(async () => {
    editor().view.focus()
    const event = new Event('paste', { bubbles: true, cancelable: true })
    const getData = (type: string) => (type === 'text/plain' ? text : '')
    Object.defineProperty(event, 'clipboardData', {
      value: { getData, types: ['text/plain'], files: [], items: [] },
    })
    editor().view.dom.dispatchEvent(event)
  })
  await settle()
}

// Prevents: a copy out of a terminal that ends in `/rc`, and Enter puts a skill in.
it('opens nothing for a sign that was pasted, until another one is typed', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await render()
  await paste('Brewed for 1m 17s\n/rev')
  expect(words()).toBe('Brewed for 1m 17s\n/rev')
  expect(rows()).toEqual([])
  // More letters on the pasted word keep it closed, as after Escape.
  await type('i')
  expect(rows()).toEqual([])
  await type(' /rev')
  expect(rows()).toEqual(['review'])
  await press('Escape')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('Brewed for 1m 17s\n/revi /rev')
})

it.each(['Log in, @sh', 'costs $rev', 'as in :rev', 'fixes #120'])(
  'sends %j as it was pasted',
  async (text) => {
    answers = { [SKILLS]: () => skills('review') }
    await render(undefined, undefined, {
      searchPullRequests: pulls(pull(120, 'Fix the login')),
      searchFiles: async () => [file('sh.ts')],
    })
    await paste(text)
    expect(rows()).toEqual([])
    await press('Enter')
    expect(onSubmit.mock.lastCall?.[0].text).toBe(text)
  },
)

it('goes on searching for what is pasted into an open menu', async () => {
  answers = { [SKILLS]: () => skills('review', 'tidy') }
  await open('look at /')
  expect(rows()).toEqual(['review', 'tidy'])
  await paste('rev')
  expect(rows()).toEqual(['review'])
  await press('Enter')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('look at /skill:review')
})

// Prevents: a file that arrives late, and the menu is back under the next Enter.
it('stays closed when something comes in front of its sign', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('see /rev')
  await press('Escape')
  await act(async () => {
    const { view } = editor()
    view.dispatch(view.state.tr.insertText('Please ', 1))
  })
  await settle()
  expect(rows()).toEqual([])
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('Please see /rev')
})

// Prevents: a menu that is back under the next Enter, though nobody typed a sign.
describe('a menu that was closed', () => {
  beforeEach(() => {
    answers = { [SKILLS]: () => skills('review') }
  })
  const history = (redo = false) =>
    press('z', { ctrlKey: true, shiftKey: redo })
  /** The caret behind the last place with this text. */
  const behind = (text: string) =>
    act(async () => {
      let at = 0
      editor().state.doc.descendants((node, pos) => {
        const found = node.text?.lastIndexOf(text) ?? -1
        if (found >= 0) at = pos + found + text.length
      })
      editor().commands.setTextSelection(at)
    })

  it.each([
    ['Tab', '- a\n  - b\n- /rev', false],
    ['Shift+Tab', '- a\n  - b\n  - /rev', true],
  ])('stays closed when %s moves its line in a list', async (_, text, back) => {
    await render(undefined, undefined, { initialText: text })
    await type('i')
    expect(rows()).toEqual(['review'])
    await press('Escape')
    const before = editor().state.doc
    await press('Tab', { shiftKey: back })
    expect(editor().state.doc.eq(before)).toBe(false)
    expect(rows()).toEqual([])
    // Another sign is another question.
    await type(' /rev')
    expect(rows()).toEqual(['review'])
  })

  it.each([
    ['Tab', '- a\n- b\n- /rv', false],
    ['Shift+Tab', '- a\n  - b\n- /rv', true],
  ])('stays closed when %s moves a line above it', async (_, text, back) => {
    await render(undefined, undefined, { initialText: text })
    await behind('/r')
    await type('e')
    expect(rows()).toEqual(['review'])
    await press('Escape')
    const before = editor().state.doc
    await behind('b')
    await press('Tab', { shiftKey: back })
    expect(editor().state.doc.eq(before)).toBe(false)
    await behind('/re')
    await settle()
    expect(rows()).toEqual([])
  })

  // The saved text has a space there that the box doesn't show.
  it('stays closed when Tab moves its line below a word beside a chip', async () => {
    const text = '- see /skill:review x\n- /rv'
    await render(undefined, undefined, { initialText: text })
    await act(async () => {
      const { state, view } = editor()
      state.doc.descendants((node, pos) => {
        if (node.text === ' x') view.dispatch(state.tr.delete(pos, pos + 1))
      })
    })
    await behind('/r')
    await type('e')
    expect(rows()).toEqual(['review'])
    await press('Escape')
    const before = editor().state.doc
    await press('Tab')
    expect(editor().state.doc.eq(before)).toBe(false)
    await settle()
    expect(rows()).toEqual([])
  })

  // The Tab folds the shown marks first then, in an edit of its own.
  it('stays closed when Tab moves its line behind an opened-up style', async () => {
    await render(undefined, undefined, { initialText: '- a\n- **b** /rv' })
    await behind('/r')
    await type('e')
    await press('Escape')
    await behind('a')
    await type('x')
    await history()
    await behind('b')
    expect(markdownSourceKey.getState(editor().state)?.revealed).toHaveLength(1)
    const before = editor().state.doc
    await press('Tab')
    expect(editor().state.doc.eq(before)).toBe(false)
    await behind('/re')
    await settle()
    expect(rows()).toEqual([])
  })

  it('stays closed when a page adds a line below', async () => {
    await open('see /rev')
    await press('Escape')
    await act(async () => insertIntoComposer('More.', { focus: false }))
    await settle()
    expect(words()).toBe('see /rev\nMore.')
    expect(rows()).toEqual([])
  })

  it('is still open when a page adds a line below an open one', async () => {
    await open('see /rev')
    await act(async () => insertIntoComposer('More.', { focus: false }))
    await settle()
    expect(rows()).toEqual(['review'])
  })

  it.each([
    ['Escape', () => press('Escape'), 'see /rev'],
    ['a paste', () => paste(' /rev'), 'see'],
  ])('stays closed by %s when the caret is back', async (_, close, text) => {
    await open(text)
    await close()
    const end = editor().state.selection.from
    for (const at of [1, end]) {
      await act(async () => void editor().commands.setTextSelection(at))
    }
    await settle()
    expect(rows()).toEqual([])
    await press('Enter')
    expect(onSubmit.mock.lastCall?.[0].text).toBe('see /rev')
  })

  it('stays closed when what was typed behind it is deleted', async () => {
    await open('see /rev')
    await press('Escape')
    await type(' x')
    for (let i = 0; i < 2; i++) {
      await act(async () => {
        const { view } = editor()
        const { from } = view.state.selection
        view.dispatch(view.state.tr.delete(from - 1, from))
      })
    }
    await settle()
    expect(words()).toBe('see /rev')
    expect(rows()).toEqual([])
  })

  it('stays closed after an undo to a line a page has added', async () => {
    await open('see /rev')
    await press('Escape')
    await act(async () => insertIntoComposer('More.', { focus: false }))
    now += 5_000
    await type(' x')
    await history()
    expect(words()).toBe('see /rev\nMore.')
    expect(rows()).toEqual([])
  })

  it('stays closed when something is written elsewhere meanwhile', async () => {
    await open('see /rev')
    await press('Escape')
    await act(async () => void editor().commands.setTextSelection(1))
    await type('Please ')
    const end = editor().state.doc.content.size - 1
    await act(async () => void editor().commands.setTextSelection(end))
    await settle()
    expect(words()).toBe('Please see /rev')
    expect(rows()).toEqual([])
  })

  it('stays closed in a style whose marks come and go', async () => {
    await render(undefined, undefined, { initialText: 'so **see /rv**' })
    await behind('/r')
    await type('e')
    expect(rows()).toEqual(['review'])
    await press('Escape')
    await act(async () => void editor().commands.setTextSelection(1))
    expect(words()).toBe('so see /rev')
    await behind('/re')
    expect(words()).toBe('so **see /rev**')
    expect(rows()).toEqual([])
  })

  it('opens for a sign typed over the closed one', async () => {
    await open('/')
    await press('Escape')
    await type('help me')
    const to = editor().state.selection.from
    await act(
      async () => void editor().commands.setTextSelection({ from: 1, to }),
    )
    await type('/')
    expect(words()).toBe('/')
    expect(rows()).toContain('review')
  })

  it('is not closed by a word that was closed before it', async () => {
    await open('/rev')
    await press('Escape')
    await act(async () =>
      editor().view.dispatch(editor().state.tr.delete(1, 5)),
    )
    await type('/')
    await paste('review')
    await act(async () =>
      editor().view.dispatch(editor().state.tr.delete(5, 8)),
    )
    await settle()
    expect(words()).toBe('/rev')
    expect(rows()).toEqual(['review'])
  })

  it('is still open when the caret is back in one that was typed', async () => {
    await open('see /rev')
    for (const at of [1, editor().state.selection.from]) {
      await act(async () => void editor().commands.setTextSelection(at))
    }
    await settle()
    expect(rows()).toEqual(['review'])
  })

  it('stays closed when its line goes back by an undo', async () => {
    await render(undefined, undefined, { initialText: '- a\n  - b\n- /rev' })
    await type('i')
    await press('Escape')
    const before = editor().state.doc
    await press('Tab')
    await history()
    expect(editor().state.doc.eq(before)).toBe(true)
    expect(rows()).toEqual([])
  })

  it('stays closed when a paste is undone and done again', async () => {
    await render()
    await paste('see /rev')
    now += 5_000
    await type(' now')
    await history()
    expect(words()).toBe('see /rev')
    expect(rows()).toEqual([])
    await history()
    expect(words()).toBe('')
    await history(true)
    expect(words()).toBe('see /rev')
    expect(rows()).toEqual([])
  })

  it('is no reason to close one that was typed, also by an undo', async () => {
    await open('/rev')
    now += 5_000
    await act(async () => {
      const { view } = editor()
      view.dispatch(view.state.tr.delete(1, view.state.selection.to))
    })
    await paste('/tidy')
    expect(rows()).toEqual([])
    await history()
    await history()
    expect(words()).toBe('/rev')
    expect(rows()).toEqual(['review'])
  })

  it('asks again for the same words typed anew', async () => {
    await render()
    await paste('/rev')
    await act(async () => {
      const { view } = editor()
      view.dispatch(view.state.tr.delete(1, view.state.selection.to))
    })
    await type('/rev')
    now += 5_000
    await type(' now')
    await history()
    expect(words()).toBe('/rev')
    expect(rows()).toEqual(['review'])
  })

  // The paste is an edit appended to an empty one then.
  it('stays closed for a paste behind a style that is opened up', async () => {
    await render(undefined, undefined, { initialText: 'so **bold**' })
    const caret = (at: number) =>
      act(async () => void editor().commands.setTextSelection(at))
    await caret(1)
    await type('x')
    await history()
    await caret(editor().state.doc.content.size - 1)
    expect(words()).toBe('so **bold**')
    expect(markdownSourceKey.getState(editor().state)?.revealed).toHaveLength(1)
    await paste(' /rev')
    expect(words()).toMatch(/ \/rev$/)
    expect(rows()).toEqual([])
  })
})

// Prevents: a command that acts at once and takes the draft with it.
it('runs a command of the page, and only its letters go', async () => {
  const run = vi.fn()
  await open('fix it /mod', undefined, [
    { command: '/model', description: 'pick one', anywhere: true, run },
    { command: '/side', description: 'ask aside' },
  ])
  expect(rows()).toEqual(['model'])
  await press('Enter')
  expect(run).toHaveBeenCalledTimes(1)
  expect(onSubmit).not.toHaveBeenCalled()
  expect(words()).toBe('fix it ')
})

it('shows why a command cannot run, and does not pick it', async () => {
  const run = vi.fn()
  const disabled = 'Not while it answers.'
  await open('/mod', undefined, [
    { command: '/model', description: 'pick one', disabled, run },
  ])
  const [row] = options()
  expect(row.getAttribute('aria-disabled')).toBe('true')
  expect(row.textContent).toContain(disabled)
  await press('Enter')
  await act(async () => {
    row.dispatchEvent(new MouseEvent('mousedown', { bubbles: true }))
  })
  expect(run).not.toHaveBeenCalled()
  expect(onSubmit).not.toHaveBeenCalled()
  expect(words()).toBe('/mod')
})

// Prevents: a menu that opens under a resting pointer picks the row below it.
it('follows the pointer only once it moves', async () => {
  answers = { [SKILLS]: () => skills('one', 'two') }
  await open('/')
  const move = (movementY: number) =>
    act(async () => {
      const event = new MouseEvent('mousemove', { bubbles: true })
      Object.defineProperties(event, {
        movementX: { value: 0 },
        movementY: { value: movementY },
      })
      options()[2].dispatchEvent(event)
    })
  await move(0)
  expect(highlighted()).toBe('compact')
  await move(3)
  expect(highlighted()).toBe('two')
})

// Prevents: `/model` doing nothing in a side chat on a phone.
it("opens the settings for the model where a phone's one row has no picker", async () => {
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: true,
    media,
    addEventListener: () => {},
    removeEventListener: () => {},
  }))
  const dialog = () => document.querySelector('[role="dialog"]')
  await render(undefined, undefined, {
    compact: true,
    modelPickerOpenRequest: 1,
  })
  expect(dialog()).toBeNull()
  await render(undefined, undefined, {
    compact: true,
    modelPickerOpenRequest: 2,
  })
  expect(dialog()?.textContent).toContain('Model')
})

// Prevents: a menu that waits for the commands of the harness the chat has left.
it("reads the new harness's commands when it changes under the open menu", async () => {
  answers = {
    [SKILLS]: () => skills('review'),
    [COMMANDS]: () => commands('init'),
  }
  await open('/', 'acp-rich-before')
  answers[COMMANDS] = () => commands('login')
  await render('acp-rich-after')
  await settle()
  expect(rows()).toEqual(['login', 'review'])
})

it('takes `(/` for a word, and a file in front of `/` for none', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('(/')
  expect(rows()).toEqual(['review'])
  await act(async () => root.render(null))
  await render(undefined, undefined, {
    initialAttachments: [
      { id: 'plan', name: 'plan.txt', type: 'text/plain', size: 1 },
    ],
  })
  await act(async () => editor().commands.focus('end'))
  await type(' /')
  expect(rows()).toEqual(['compact', 'review'])
})

it('shows the highlighted row in full when it is cut off', async () => {
  const wide = vi
    .spyOn(HTMLElement.prototype, 'scrollWidth', 'get')
    .mockImplementation(function (this: HTMLElement) {
      return this.textContent?.startsWith('about') ? 400 : 0
    })
  const card = () => document.querySelector('[data-composer-menu-row]')
  answers = { [SKILLS]: () => skills('review', 'plan') }
  await open('/', undefined, [{ command: '/model', description: 'pick one' }])
  expect(highlighted()).toBe('model')
  expect(card()).toBeNull()
  await press('ArrowDown')
  await press('ArrowDown')
  expect(highlighted()).toBe('review')
  expect(card()?.textContent).toBe('reviewabout review')
  // The row has the whole text, so a screen reader hears it once.
  expect(card()?.getAttribute('aria-hidden')).toBe('true')
  await press('ArrowDown')
  expect(card()?.textContent).toBe('planabout plan')
  await press('Escape')
  expect(card()).toBeNull()
  wide.mockRestore()
})

it('lists only the skills behind $, and puts in the one picked', async () => {
  answers = {
    [SKILLS]: () => skills('review', 'plan'),
    [COMMANDS]: () => commands('init'),
  }
  await open('Use $', 'acp-rich-dollar', [
    { command: '/model', description: 'pick one', anywhere: true },
  ])
  expect(rows()).toEqual(['review', 'plan'])
  // Nothing says yet that a skill is meant: `5 $` is a price.
  expect(highlighted()).toBeUndefined()
  await type('rev')
  expect(rows()).toEqual(['review'])
  await press('Enter')
  expect(onSubmit).not.toHaveBeenCalled()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('Use /skill:review')
})

// Prevents: a skill that goes out as bare words, because its token touches `，`.
it('puts a space before a skill behind $ where the words have none', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('请用，$review')
  await press('Enter')
  expect(words()).toMatch(/^请用， ￼ /)
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('请用， /skill:review')
})

// Prevents: a smile or a price that turns into a skill on Enter.
it.each(['great :D', ':-p', 'about 5 $'])('sends %j as it is', async (text) => {
  answers = { [SKILLS]: () => skills('devices', 'test-plan') }
  await open(text)
  expect(document.querySelector('[data-composer-menu]')).not.toBeNull()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe(text)
})

// Prevents: a text that never comes because somebody looked at another window.
it('puts the text of a skill in while the box has no caret', async () => {
  const { answer, land } = late({ id: 'review', body: 'Read the diff' })
  answers = { [SKILLS]: () => skills('review'), [SKILL]: answer }
  await open('Now :rev')
  await press('Enter')
  await act(async () => editor().view.dom.blur())
  await settle()
  await land()
  await settle()
  expect(words()).toContain('Now Read the diff')
  expect(words()).not.toContain(':rev')
  expect(editor().isFocused).toBe(false)
})

it('puts the text of a skill behind : where its name was', async () => {
  const { answer, land } = late({
    id: 'review',
    body: '# Review\n\n- Read the diff\n- Say what breaks\n',
  })
  answers = { [SKILLS]: () => skills('review'), [SKILL]: answer }
  await open(':rev')
  await press('Enter')
  expect(call).toHaveBeenCalledWith(SKILL, { id: 'review' }, expect.anything())
  // The text is on its way: a second Enter does not send `:rev`.
  expect(document.body.textContent).toContain("Reading the skill's text")
  await press('Enter')
  expect(onSubmit).not.toHaveBeenCalled()
  await land()
  await settle()
  expect(document.querySelector('[data-composer-menu]')).toBeNull()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe(
    '# Review\n\n- Read the diff\n- Say what breaks',
  )
})

// Prevents: a text that lands in a sentence somebody has gone on writing.
it.each([
  ['wrote on', () => type(' x'), ':rev x'],
  ['closed the menu', () => press('Escape'), ':rev'],
])(
  'leaves the draft alone when the person %s meanwhile',
  async (_, meanwhile, left) => {
    const { answer, land } = late({ id: 'review', body: 'Read the diff.' })
    answers = { [SKILLS]: () => skills('review'), [SKILL]: answer }
    await open(':rev')
    await press('Enter')
    await meanwhile()
    await land()
    await settle()
    expect(words()).toBe(left)
  },
)

it.each([
  ['fails', () => Promise.reject(new Error('gone'))],
  ['is empty', () => ({ id: 'review', body: ' ' })],
])('keeps the draft and says so when reading a skill %s', async (_, answer) => {
  answers = { [SKILLS]: () => skills('review'), [SKILL]: answer }
  await open(':rev')
  await press('Enter')
  expect(words()).toBe(':rev')
  expect(document.querySelector('[role="alert"]')?.textContent).toContain(
    'review could not be read',
  )
})

const TICKET = '6ac4f6df-ec84-83e9-b480-4b54b9931ce0'
const kanban: MentionProvider = {
  v: 1,
  name: 'kanban',
  label: 'Tickets',
  search: 'kanban::mention::search',
  getFunctionId: 'kanban::mention::get',
}

// `lib/mentions/at-trigger` has the rule; `MentionsPlugin.test` tests it.
describe('names with spaces behind @', () => {
  const own = getMentionRuntime()
  const search = vi.fn<MentionRuntime['search']>()
  const chip = `@kanban(id="${TICKET}")`
  const fix = { id: TICKET, label: 'Fix login redirect' }
  /** Key by key, each drawn before the next. */
  const keys = async (text: string) => {
    for (const char of text) await type(char)
  }
  const wait = () =>
    act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 300))
    })
  const listed = () =>
    options().some((row) => row.textContent?.includes(fix.label))

  beforeEach(async () => {
    search.mockReset().mockImplementation(async () => [fix])
    setMentionRuntime({
      listProviders: async () => [kanban],
      search,
      get: async () => fix,
    })
    await render()
  })
  afterEach(() => setMentionRuntime(own))

  it('finds one by its whole name and replaces all of it', async () => {
    const onTextChange = vi.fn()
    await render(undefined, undefined, { onTextChange })
    await keys('see @fix login re')
    await wait()
    expect(listed()).toBe(true)
    await press('Enter')
    expect(onSubmit).not.toHaveBeenCalled()
    expect(onTextChange.mock.lastCall?.[0]).toBe(`see ${chip} `)
  })

  it.each(['@fix the tests', 'ask @anna about it'])(
    'sends the sentence %j as it is',
    async (text) => {
      if (text.includes('anna')) search.mockImplementation(async () => [])
      await keys(text)
      await wait()
      expect(options()).toHaveLength(0)
      await press('Enter')
      expect(onSubmit).toHaveBeenCalledExactlyOnceWith(
        expect.objectContaining({ text }),
      )
    },
  )

  it.each([
    [' login', true],
    [' the tests', false],
  ])('holds a slow answer against "@fix%s"', async (rest, fits) => {
    let answer = (_: MentionItem[]) => {}
    search.mockImplementation((_provider, { query }) =>
      query === 'fix'
        ? new Promise((resolve) => (answer = resolve))
        : Promise.resolve([fix]),
    )
    await keys('@fix')
    await wait()
    await keys(rest)
    expect(listed()).toBe(false)
    await act(async () => answer([fix]))
    await wait()
    expect(listed()).toBe(fits)
    await press('Enter')
    expect(onSubmit).toHaveBeenCalledTimes(fits ? 0 : 1)
  })

  it('stays closed past a space after Escape', async () => {
    await keys('@fix ')
    await wait()
    expect(listed()).toBe(true)
    await press('Escape')
    await keys('login')
    await wait()
    expect(options()).toHaveLength(0)
    await press('Enter')
    expect(onSubmit).toHaveBeenCalledTimes(1)
  })

  it('gives way to another sign, and searches nothing in code', async () => {
    answers = { [SKILLS]: () => skills('review') }
    await keys('@fix $rev')
    expect(rows()).toEqual(['review'])
    await act(async () => editor().commands.clearContent())
    await keys('so @fix login')
    await wait()
    expect(listed()).toBe(true)
    await act(async () => editor().chain().clearContent().setCodeBlock().run())
    await keys('so @fix login')
    await wait()
    expect(editor().isActive('codeBlock')).toBe(true)
    expect(listed()).toBe(false)
  })

  // Prevents: a look into another window that ends the search for good.
  it('goes on when the caret comes back', async () => {
    const leave = () => act(async () => field().blur())
    await keys('@fix lo')
    await wait()
    await leave()
    expect(options()).toHaveLength(0)
    await keys('gin')
    await wait()
    expect(listed()).toBe(true)
  })

  // Prevents: a menu that Escape closed, back under an Enter that sends.
  it('stays closed after Escape when the caret comes back', async () => {
    await keys('@fix lo')
    await wait()
    expect(listed()).toBe(true)
    await press('Escape')
    await act(async () => field().blur())
    await act(async () => editor().view.focus())
    await wait()
    expect(options()).toHaveLength(0)
    await keys('gin')
    await wait()
    expect(options()).toHaveLength(0)
    await press('Enter')
    expect(onSubmit).toHaveBeenCalledTimes(1)
  })

  it('stays closed after Escape behind another sign', async () => {
    answers = { [SKILLS]: () => skills('review') }
    await keys('@fix ')
    await wait()
    await press('Escape')
    await keys('$')
    expect(rows()).toEqual(['review'])
    await press('Escape')
    await act(async () => {
      const { tr, selection } = editor().state
      editor().view.dispatch(tr.delete(selection.from - 1, selection.from))
    })
    await wait()
    expect(options()).toHaveLength(0)
    // Another `@` is a search of its own.
    await keys('and @fix')
    await wait()
    expect(listed()).toBe(true)
  })

  it('finds a name that has another sign in it', async () => {
    const both = { id: TICKET, label: 'Login / signup' }
    search.mockImplementation(async () => [both])
    await keys('@Login / signup')
    await wait()
    expect(document.body.textContent).toContain(both.label)
    await press('Enter')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  // The `/` had taken over; the rest of the name comes out of the clipboard.
  it('goes on when the rest of a name is pasted behind another sign', async () => {
    const both = { id: TICKET, label: 'Login / signup' }
    search.mockImplementation(async () => [both])
    await keys('@Login /')
    await paste(' signup')
    await wait()
    expect(document.body.textContent).toContain(both.label)
    await press('Enter')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('goes on when another sign was a slip', async () => {
    await keys('@fix $')
    await act(async () => {
      const { tr, selection } = editor().state
      editor().view.dispatch(tr.delete(selection.from - 1, selection.from))
    })
    await wait()
    expect(listed()).toBe(true)
  })

  // Prevents: Pinyin, whose open text has spaces, that ends the search.
  it('goes on with the word an input method puts in', async () => {
    const meeting = { id: TICKET, label: '项目 会议' }
    search.mockImplementation(async () => [meeting])
    const compose = (step: 'start' | 'end') =>
      act(async () => {
        field().dispatchEvent(
          new CompositionEvent(`composition${step}`, { bubbles: true }),
        )
      })
    await keys('@项目 ')
    await wait()
    await compose('start')
    await keys('hui yi')
    await wait()
    await wait()
    expect(options()).toHaveLength(0)
    await act(async () => {
      const { tr, selection } = editor().state
      editor().view.dispatch(
        tr.insertText('会议', selection.from - 6, selection.from),
      )
    })
    await compose('end')
    await wait()
    expect(document.body.textContent).toContain(meeting.label)
    await press('Enter')
    expect(onSubmit).not.toHaveBeenCalled()
  })
})

it('lists skills behind a name with a colon that is no worker', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('@bob: please $rev')
  expect(rows()).toEqual(['review'])
})

// Prevents: a text put into a place the editor has left, before it is drawn.
it('drops the text of a skill when a letter comes with it', async () => {
  const { answer, land } = late({ id: 'review', body: 'Read the diff.' })
  answers = { [SKILLS]: () => skills('review'), [SKILL]: answer }
  await open(':rev')
  await press('Enter')
  await act(async () => {
    void land()
    editor().view.dispatch(editor().state.tr.insertText('x'))
  })
  await settle()
  expect(words()).toBe(':revx')
})

it('does not revive a reading that was called off', async () => {
  const { answer, land } = late({ id: 'review', body: 'Read the diff.' })
  answers = { [SKILLS]: () => skills('review'), [SKILL]: answer }
  await open(':rev')
  await press('Enter')
  await press('Escape')
  await act(async () => editor().view.dispatch(editor().state.tr.delete(1, 5)))
  await type(':rev')
  expect(rows()).toEqual(['review'])
  await land()
  await settle()
  expect(words()).toBe(':rev')
})

const pull = (number: number, title: string): PullRequestHit => ({
  number,
  title,
  url: `https://github.com/acme/shop/pull/${number}`,
  state: 'open',
  author: 'octocat',
})
const pulls = (...listed: PullRequestHit[]) => ({
  list: vi.fn(async () => listed),
  find: vi.fn(async (): Promise<PullRequestHit | null> => null),
})
const file = (path: string): FileHit => ({ path, kind: 'file' })

it('lists the pull requests behind a bare #, and puts in the address', async () => {
  const search = pulls(pull(120, 'Fix the login'), pull(12, 'Add a cart'))
  await render(undefined, undefined, { searchPullRequests: search })
  await type('Look at #')
  expect(rows()).toEqual(['#120', '#12'])
  expect(highlighted()).toBeUndefined()
  await type('login')
  expect(rows()).toEqual(['#120'])
  await press('Enter')
  expect(words()).toBe('Look at https://github.com/acme/shop/pull/120 ')
  expect(search.list).toHaveBeenCalledTimes(1)
})

// Prevents: `fixes #12`, an issue, that goes out as pull request 120.
it('takes Enter for the whole number only', async () => {
  const search = pulls(pull(120, 'Fix the login'))
  const searchFiles = async () => [file('sales-12.csv')]
  await render(undefined, undefined, {
    searchPullRequests: search,
    searchFiles,
  })
  await type('fixes #12')
  await vi.waitFor(() => expect(rows()).toEqual(['#120', 'sales-12.csv']))
  expect(highlighted()).toBeUndefined()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('fixes #12')
  await type('see #120')
  expect(highlighted()).toBe('#120')
})

// Prevents: `fixes #120`, left unsent, that goes out as the address.
it('leaves a number in an unsent draft as it is', async () => {
  const search = pulls(pull(120, 'Fix the login'))
  await render(undefined, undefined, {
    searchPullRequests: search,
    initialText: 'fixes #120',
  })
  await act(async () => editor().commands.focus('end'))
  await settle()
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('fixes #120')
  await type('see #120')
  expect(rows()).toEqual(['#120'])
})

it('looks up a number that is not among the open ones', async () => {
  const search = pulls(pull(120, 'Fix the login'))
  search.find.mockResolvedValue({
    ...pull(7, 'The first page'),
    state: 'merged',
  })
  await render(undefined, undefined, { searchPullRequests: search })
  await type('see #7')
  await vi.waitFor(() => expect(rows()).toEqual(['#7']))
  expect(highlighted()).toBe('#7')
})

it('puts pull requests behind the files for words', async () => {
  const search = pulls(pull(120, 'Fix the login'))
  const searchFiles = async () => [file('src/login.ts')]
  await render(undefined, undefined, {
    searchPullRequests: search,
    searchFiles,
  })
  await type('see #login')
  await vi.waitFor(() => expect(rows()).toEqual(['login.ts', '#120']))
  await press('Enter')
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('see #file(src/login.ts)')
})

it('has files only behind # without a repository', async () => {
  const searchFiles = async () => [file('src/login.ts')]
  await render(undefined, undefined, { searchFiles })
  await type('see #')
  expect(rows()).toEqual([])
  await type('login')
  await vi.waitFor(() => expect(rows()).toEqual(['login.ts']))
})

// Prevents: "show more" that drops the highlight, and an Enter that sends.
it('goes on at the first new row of a longer list behind a number', async () => {
  const searchFiles = async () =>
    Array.from({ length: 25 }, (_, i) => file(`sales-12-${i}.csv`))
  await render(undefined, undefined, {
    searchPullRequests: pulls(),
    searchFiles,
  })
  await type('see #12')
  await vi.waitFor(() => expect(rows()).toHaveLength(11))
  expect(highlighted()).toBeUndefined()
  await press('ArrowUp')
  await press('Enter')
  expect(rows().length).toBeGreaterThan(11)
  expect(highlighted()).toBe(rows()[10])
  expect(onSubmit).not.toHaveBeenCalled()
})

// Prevents: a file under the Enter meant for the pull request above it.
it('highlights nothing for words until the files are there', async () => {
  let land = (_: FileHit[]) => {}
  const searchFiles = vi.fn(() => new Promise<FileHit[]>((r) => (land = r)))
  const search = pulls(pull(120, 'Fix the login'))
  await render(undefined, undefined, {
    searchPullRequests: search,
    searchFiles,
  })
  await type('see #login')
  expect(rows()).toEqual(['#120'])
  expect(highlighted()).toBeUndefined()
  await vi.waitFor(() => expect(searchFiles).toHaveBeenCalled())
  await press('ArrowDown')
  expect(highlighted()).toBe('#120')
  await act(async () => land([file('src/login.ts')]))
  expect(rows()).toEqual(['login.ts', '#120'])
  expect(highlighted()).toBe('#120')
})

// Prevents: another file under the Enter, because the letters went on.
it('stays on a file behind # while the next letters are searched', async () => {
  let land = (_: FileHit[]) => {}
  const searchFiles = vi.fn((query: string) =>
    query === 'lo'
      ? Promise.resolve([file('src/login.ts')])
      : new Promise<FileHit[]>((resolve) => (land = resolve)),
  )
  await render(undefined, undefined, {
    searchPullRequests: pulls(),
    searchFiles,
  })
  await type('see #lo')
  await vi.waitFor(() => expect(highlighted()).toBe('login.ts'))
  await type('g')
  expect(highlighted()).toBe('login.ts')
  await vi.waitFor(() => expect(searchFiles).toHaveBeenLastCalledWith('log'))
  await act(async () => land([file('log'), file('src/login.ts')]))
  expect(rows()).toEqual(['log', 'login.ts'])
  expect(highlighted()).toBe('login.ts')
})

it('sends a number with a full stop behind it', async () => {
  const searchFiles = async () => [file('sales-12.csv')]
  await render(undefined, undefined, {
    searchPullRequests: pulls(),
    searchFiles,
  })
  await type('fixes #12.')
  await vi.waitFor(() => expect(rows()).toEqual(['sales-12.csv']))
  await press('Enter')
  expect(onSubmit.mock.lastCall?.[0].text).toBe('fixes #12.')
})

// Prevents: a menu that counts as open after the person has typed past it.
it.each(['/rev why', '$rev why', ':rev why', '@sh why', '#12 why'])(
  'sends %j when it went on before the menu was drawn',
  async (text) => {
    answers = { [SKILLS]: () => skills('review') }
    const search = pulls(pull(12, 'Fix the login'))
    await render(undefined, undefined, {
      searchPullRequests: search,
      searchFiles: async () => [file('sh.ts')],
      functionEntries: [{ id: 'shell::exec', description: '' }],
    } as Partial<Props>)
    // One act: React draws nothing in between, not even before Enter.
    await act(async () => {
      editor().view.focus()
      for (const char of text) {
        editor().view.dispatch(editor().state.tr.insertText(char))
      }
      field().dispatchEvent(
        new KeyboardEvent('keydown', {
          key: 'Enter',
          bubbles: true,
          cancelable: true,
        }),
      )
    })
    await settle()
    expect(onSubmit.mock.lastCall?.[0].text).toBe(text)
    // And the next message goes with Enter too.
    await type('plain words')
    await press('Enter')
    expect(onSubmit.mock.lastCall?.[0].text).toBe('plain words')
  },
)
