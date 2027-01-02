// @vitest-environment jsdom

import {
  $createParagraphNode,
  $createTextNode,
  $getRoot,
  type LexicalEditor,
} from 'lexical'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { SlashCommand } from '@/lib/slash-commands'
import { LexicalShell } from '../LexicalShell'

const SKILLS = 'directory::skills::list'
const COMMANDS = 'harness::harnesses::commands'

const call = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  getIiiClient: async () => ({ call }),
}))

let container: HTMLDivElement
let root: Root
/** What each function answers; a function that throws fails the call. */
let answers: Record<string, () => unknown>
let now = Date.now()

const skills = (...ids: string[]) => ({
  skills: ids.map((id) => ({ id, title: id, description: `about ${id}` })),
})
const commands = (...names: string[]) => ({
  commands: names.map((name) => ({ name, description: `does ${name}` })),
})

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
  // The lists are kept for the page: each test finds them old.
  now += 60_000
  vi.spyOn(Date, 'now').mockImplementation(() => now)
  call.mockReset()
  call.mockImplementation(async (fn: string) => answers[fn]?.())
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(async () => root.unmount())
  container.remove()
  Reflect.deleteProperty(Range.prototype, 'getBoundingClientRect')
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

async function settle() {
  for (let i = 0; i < 5; i++) {
    await act(async () => {
      await new Promise<void>((resolve) => setTimeout(resolve, 0))
    })
  }
}

async function open(text: string, harness?: string, page?: SlashCommand[]) {
  const onSubmit = vi.fn()
  let editor!: LexicalEditor
  await act(async () => {
    root.render(
      <LexicalShell
        clearToken={0}
        onChange={() => {}}
        onSubmit={onSubmit}
        slashCompact={!harness}
        slashHarness={harness}
        slashCommands={page}
        initialContent={(instance) => {
          editor = instance
          $getRoot().append(
            ...text
              .split('\n')
              .map((line) =>
                $createParagraphNode().append($createTextNode(line)),
              ),
          )
        }}
      />,
    )
  })
  await act(async () => {
    editor.update(() => $getRoot().selectEnd(), { discrete: true })
  })
  await settle()
  return { editor, onSubmit }
}

/** The text becomes `now`, and nothing has been drawn since. */
function retype(editor: LexicalEditor, now: string) {
  const type = () => {
    const words = $createTextNode(now)
    $getRoot().getFirstDescendant()?.replace(words)
    words.selectEnd()
  }
  editor.update(type, { discrete: true })
}

type Key = 'Enter' | 'ArrowDown' | 'ArrowUp'

function strike(key: Key) {
  const editable = container.querySelector('[aria-label="message composer"]')
  editable?.dispatchEvent(
    new KeyboardEvent('keydown', {
      key,
      code: key,
      keyCode: { Enter: 13, ArrowUp: 38, ArrowDown: 40 }[key],
      bubbles: true,
      cancelable: true,
    }),
  )
}

async function press(key: Key) {
  await act(async () => strike(key))
  await settle()
}

const rows = () =>
  [...document.querySelectorAll('[role="option"]')].map(
    (row) => row.children[1]?.textContent,
  )
const highlighted = () =>
  document.querySelector('[role="option"][aria-selected="true"]')?.children[1]
    ?.textContent
const activeRow = () =>
  container
    .querySelector('[aria-label="message composer"]')
    ?.getAttribute('aria-activedescendant')
const calls = (fn: string) => call.mock.calls.filter(([id]) => id === fn).length

// Prevents: a chat with Claude Code or Codex that can't reach the skills, or a
// skill that can't be picked because the agent has a command of its name.
it('lists the commands of the harness and the skills together', async () => {
  answers = {
    [SKILLS]: () => skills('coder/index', 'review'),
    [COMMANDS]: () => commands('init', 'review'),
  }
  await open('/', 'acp-one')
  expect(rows()).toEqual(['init', 'review', 'coder/index', 'review'])
  // The list with the rows has its heading as its name.
  const list = document.querySelector('[role="option"]')?.parentElement
  const heading = list?.getAttribute('aria-labelledby') ?? ''
  expect(document.getElementById(heading)?.textContent).toBe(
    'Commands and skills',
  )
})

// Prevents: a failed read that empties the menu.
it('keeps the skills it has when they cannot be read again, and says so', async () => {
  answers = { [SKILLS]: () => skills('coder/index', 'review') }
  await open('/')
  await act(async () => root.render(null))
  now += 60_000
  answers = {
    [SKILLS]: () => {
      throw new Error('no directory')
    },
  }
  await open('/')
  expect(rows()).toEqual(['compact', 'coder/index', 'review'])
  expect(document.body.textContent).toContain('Could not load your skills')
})

// Prevents: a read at every opening.
it('reads the lists again only once they are old', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('/')
  await act(async () => root.render(null))
  await open('/')
  expect(calls(SKILLS)).toBe(1)
  expect(rows()).toEqual(['compact', 'review'])
})

// Prevents: `/compact` picked where it is only a word.
it('offers only skills behind other words', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('please /')
  expect(rows()).toEqual(['review'])
})

it('counts the lines before it as other words, unless they are blank', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('please\n/')
  expect(rows()).toEqual(['review'])
  await act(async () => root.render(null))
  await open('  \n/')
  expect(rows()).toEqual(['compact', 'review'])
})

// Prevents: a menu that vanishes without a word, or holds Enter back.
it('says that nothing matches, and Enter still sends', async () => {
  answers = { [SKILLS]: () => skills('review') }
  const { onSubmit } = await open('/zzz')
  expect(rows()).toEqual([])
  expect(document.body.textContent).toContain('No matching command')
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledTimes(1)
})

// Prevents: "look in /tmp" turns into "look in template-picker" on Enter, and
// Claude Code's `/cost`, which it doesn't list, into a skill.
it('takes Enter for a close spelling only once somebody moves to it', async () => {
  answers = { [SKILLS]: () => skills('template-picker') }
  const { editor, onSubmit } = await open('look in /t')
  const text = () =>
    editor.getEditorState().read(() => $getRoot().getTextContent())
  expect(highlighted()).toBe('template-picker')
  await act(async () => {
    editor.update(
      () => {
        const [node] = $getRoot().getAllTextNodes()
        node.setTextContent('look in /tmp').select()
      },
      { discrete: true },
    )
  })
  await settle()
  expect(rows()).toEqual(['template-picker'])
  expect(highlighted()).toBeUndefined()
  expect(document.body.textContent).toContain('No command of this name')
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(text()).toBe('look in /tmp')

  await press('ArrowDown')
  expect(highlighted()).toBe('template-picker')
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(text()).toContain('look in /skill:template-picker')
})

// Prevents: the same, because the list came after the word was typed.
it('takes no Enter for a close spelling that lands late', async () => {
  let land = () => {}
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () =>
      new Promise((resolve) => {
        land = () => resolve(commands('atlas', 'template-picker'))
      }),
  }
  const { onSubmit } = await open('/tmp', 'acp-slow')
  expect(rows()).toEqual([])
  await act(async () => land())
  await settle()
  expect(rows()).toEqual(['template-picker'])
  expect(highlighted()).toBeUndefined()
  expect(activeRow()).toBeNull()
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledTimes(1)
  await press('ArrowUp')
  expect(highlighted()).toBe('template-picker')
  expect(activeRow()).toBe('typeahead-item-0')
})

// Prevents: a better match that lands late takes the row somebody moved to.
it('keeps the row somebody moved to when a better match lands', async () => {
  let land = () => {}
  answers = {
    [SKILLS]: () => skills('template-picker'),
    [COMMANDS]: () =>
      new Promise((resolve) => {
        land = () => resolve(commands('tmp-clean'))
      }),
  }
  const { editor } = await open('/tmp', 'acp-better')
  await press('ArrowDown')
  expect(highlighted()).toBe('template-picker')
  await act(async () => land())
  await settle()
  expect(rows()).toEqual(['tmp-clean', 'template-picker'])
  expect(highlighted()).toBe('template-picker')
  await press('Enter')
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    '/skill:template-picker ',
  )
})

// Prevents: Enter on another command than the highlighted one, because a list
// landed in between.
it('keeps the highlight on its row when a list lands late', async () => {
  let land!: (value: unknown) => void
  answers = {
    [SKILLS]: () => skills('review'),
    [COMMANDS]: () =>
      new Promise((resolve) => {
        land = resolve
      }),
  }
  const { editor, onSubmit } = await open('/', 'acp-late')
  expect(highlighted()).toBe('review')
  await act(async () => land(commands('init', 'login')))
  await settle()
  expect(rows()).toEqual(['init', 'login', 'review'])
  expect(highlighted()).toBe('review')
  await press('Enter')
  expect(onSubmit).not.toHaveBeenCalled()
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    '/skill:review ',
  )
})

const pageCommand = (over: Partial<SlashCommand> = {}): SlashCommand => ({
  command: '/model',
  description: 'choose a model',
  ...over,
})

// Prevents: a command that acts at once and takes the draft with it.
it('runs a command of the page behind other words, and only its letters go', async () => {
  answers = { [SKILLS]: () => skills('review') }
  const run = vi.fn()
  const { editor, onSubmit } = await open('fix it /mod', undefined, [
    pageCommand({ anywhere: true, run }),
    pageCommand({ command: '/side' }),
  ])
  expect(rows()).toEqual(['model'])
  await press('Enter')
  expect(run).toHaveBeenCalledTimes(1)
  expect(onSubmit).not.toHaveBeenCalled()
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    'fix it ',
  )
})

// Prevents: "/mo" stays in the message when Enter comes right behind "/mod",
// because Lexical's menu had not been told of the last letters yet.
it.each([
  ['fix it /mod', 'fix it /model'],
  ['fix it /model', 'fix it /mod'],
  ['/model', '/mod'],
])(
  'takes the whole word when "%s" has just become "%s"',
  async (known, now) => {
    answers = { [SKILLS]: () => skills() }
    const run = vi.fn()
    const { editor } = await open(known, undefined, [
      pageCommand({ anywhere: true, run }),
    ])
    await act(async () => {
      retype(editor, now)
      strike('Enter')
    })
    await settle()
    expect(run).toHaveBeenCalledTimes(1)
    expect(
      editor.getEditorState().read(() => $getRoot().getTextContent()),
    ).toBe(now.slice(0, now.indexOf('/')))
  },
)

// Prevents: `/modem`, typed at once, opens the model picker.
it('picks no row that the word is past by now', async () => {
  answers = { [SKILLS]: () => skills() }
  const run = vi.fn()
  const { editor } = await open('fix it /mod', undefined, [
    pageCommand({ anywhere: true, run }),
  ])
  await act(async () => {
    retype(editor, 'fix it /modem')
    strike('Enter')
  })
  await settle()
  expect(run).not.toHaveBeenCalled()
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    'fix it /modem',
  )
})

it('shows why a command cannot run, and does not pick it', async () => {
  answers = { [SKILLS]: () => skills('review') }
  const run = vi.fn()
  const { editor, onSubmit } = await open('/mod', undefined, [
    pageCommand({ disabled: 'Not while it answers.', run }),
  ])
  const row = document.querySelector('[role="option"]')
  expect(row?.getAttribute('aria-disabled')).toBe('true')
  expect(row?.textContent).toContain('Not while it answers.')
  await press('Enter')
  expect(run).not.toHaveBeenCalled()
  expect(onSubmit).not.toHaveBeenCalled()
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    '/mod',
  )
})

// Prevents: an agent's own `/model`, which this console doesn't follow, picked
// in place of the page's.
it("puts the page's command in the place of the agent's", async () => {
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () => commands('model', 'init'),
  }
  await open('/', 'acp-two', [pageCommand()])
  expect(rows()).toEqual(['model', 'init'])
  expect(document.body.textContent).toContain('choose a model')
})

it("leaves the agent's command where the page's comes second", async () => {
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () => commands('Side'),
  }
  const side = { command: '/side', description: 'of the page', yields: true }
  const btw = { ...side, command: '/btw' }
  await open('/', 'acp-own', [side, btw])
  expect(rows()).toEqual(['btw', 'Side'])
  expect(document.body.textContent).toContain('does Side')
})

it('labels each skill with where it comes from', async () => {
  const from = (id: string, source?: object) => ({ id, title: id, source })
  answers = {
    [SKILLS]: () => ({
      skills: [
        from('board', { kind: 'worker', worker: 'kanban' }),
        from('mine', { kind: 'global' }),
        from('ours', { kind: 'local' }),
        from('plan', { kind: 'kit', kit: 'acme/team' }),
        // An older Directory says nothing, a newer one something else.
        from('old'),
        from('new', { kind: 'cloud' }),
      ],
    }),
  }
  await open('/skill:')
  const labels = [...document.querySelectorAll('[role="option"]')].map(
    (row) => row.querySelector('[data-skill-origin]')?.textContent,
  )
  expect(labels).toEqual([
    'kanban',
    'Personal',
    'Project',
    'acme/team',
    undefined,
    undefined,
  ])
})

// Prevents: a note at every opening on an engine that never had the list.
it('is silent about a list the engine does not have', async () => {
  answers = {
    [SKILLS]: () => skills('review'),
    [COMMANDS]: () => {
      throw Object.assign(new Error('nobody offers it'), {
        code: 'function_not_found',
      })
    },
  }
  await open('/', 'acp-without')
  expect(rows()).toEqual(['review'])
  expect(document.body.textContent).not.toContain('Could not load')
})

it('names the highlighted row to a screen reader', async () => {
  answers = { [SKILLS]: () => skills('review') }
  await open('/')
  await press('ArrowDown')
  const editable = container.querySelector('[aria-label="message composer"]')
  const active = editable?.getAttribute('aria-activedescendant')
  expect(document.getElementById(active ?? '')?.textContent).toContain('review')
})

// Prevents: a menu that waits for the commands of the harness the chat has left.
it("reads the new harness's commands when it changes under the open menu", async () => {
  answers = {
    [SKILLS]: () => skills('review'),
    [COMMANDS]: () => commands('init'),
  }
  await open('/', 'acp-before')
  answers[COMMANDS] = () => commands('login')
  await act(async () =>
    root.render(
      <LexicalShell
        clearToken={0}
        onChange={() => {}}
        onSubmit={() => {}}
        slashCompact={false}
        slashHarness="acp-after"
      />,
    ),
  )
  await settle()
  expect(rows()).toEqual(['login', 'review'])
})

it('lists what workers bring, under names of their own', async () => {
  const brought = (worker: string, name: string) => ({
    function_id: `${worker}::command`,
    worker_name: worker,
    metadata: { command: { name, description: `from ${worker}` } },
  })
  answers = {
    [SKILLS]: () => skills('review'),
    [COMMANDS]: () => commands('init'),
    'engine::functions::list': () => ({
      functions: [brought('kanban', 'standup'), brought('notes', 'init')],
    }),
  }
  await open('/', 'acp-workers')
  expect(rows()).toEqual(['init', 'standup', 'notes:init', 'review'])
  await act(async () => root.render(null))
  const { editor } = await open('/stand', 'acp-workers')
  expect(rows()).toEqual(['standup'])
  await press('Enter')
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    '/standup ',
  )
})

const ofWorker = (worker: string, name: string) => ({
  function_id: `${worker}::command::${name}`,
  worker_name: worker,
  metadata: { command: { name, description: `from ${worker}` } },
})

// Prevents: Enter picks the agent's `/review` in place of the worker's that was
// highlighted, because the worker's is written otherwise by then.
it('stays on the command somebody moved to when its name changes', async () => {
  let land = () => {}
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () => commands('plan'),
    'engine::functions::list': () => ({
      functions: [ofWorker('kanban', 'review')],
    }),
  }
  // Read once, so that the menu knows the agent's names.
  await open('/', 'acp-names')
  await act(async () => root.render(null))
  now += 60_000
  answers[COMMANDS] = () =>
    new Promise((resolve) => {
      land = () => resolve(commands('review', 'preview'))
    })
  const { editor } = await open('/rev', 'acp-names')
  expect(highlighted()).toBe('review')
  await act(async () => land())
  await settle()
  expect(rows()).toContain('kanban:review')
  expect(highlighted()).toBe('kanban:review')
  await press('Enter')
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    '/kanban:review ',
  )
})

it('leaves out what the agent has under the full name too', async () => {
  answers = {
    [SKILLS]: () => skills(),
    [COMMANDS]: () => commands('draft', 'writer:draft'),
    'engine::functions::list': () => ({
      functions: [ofWorker('writer', 'draft')],
    }),
  }
  await open('/', 'acp-full')
  expect(rows()).toEqual(['draft', 'writer:draft'])
  expect(document.body.textContent).not.toContain('from writer')
})

// Prevents: the command under the highlight goes away, and Enter runs another.
it('picks no other command when the highlighted one goes away', async () => {
  let land = () => {}
  let landSkills = () => {}
  answers = {
    [SKILLS]: () => skills('stand-down'),
    'engine::functions::list': () => ({
      functions: [ofWorker('kanban', 'stand')],
    }),
  }
  await open('/')
  await act(async () => root.render(null))
  now += 60_000
  answers['engine::functions::list'] = () =>
    new Promise((resolve) => {
      land = () => resolve({ functions: [] })
    })
  answers[SKILLS] = () =>
    new Promise((resolve) => {
      landSkills = () => resolve(skills('stand-down'))
    })
  const { editor, onSubmit } = await open('/stand')
  expect(highlighted()).toBe('stand')
  await act(async () => land())
  await settle()
  expect(rows()).toEqual(['stand-down'])
  expect(highlighted()).toBeUndefined()
  // Nor once another list lands after that.
  await act(async () => landSkills())
  await settle()
  expect(highlighted()).toBeUndefined()
  await press('Enter')
  expect(onSubmit).toHaveBeenCalledTimes(1)
  expect(editor.getEditorState().read(() => $getRoot().getTextContent())).toBe(
    '/stand',
  )
})
