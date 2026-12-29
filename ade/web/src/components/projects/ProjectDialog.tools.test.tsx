// @vitest-environment jsdom

import { act, createContext, useContext } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import {
  resetChatSettingsForTests,
  seedChatSettingsForTests,
} from '@/hooks/use-chat-settings'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@/components/chat/DirectoryPicker', () => ({
  DirectoryPicker: () => null,
}))

// The dropdown as a native select: opening the real one is the browser spec's.
interface Dropdown {
  value: string
  items: { value: string; label: string }[]
  disabled?: boolean
  onValueChange: (value: string) => void
}
vi.mock('@/components/shadcn/select', async (importOriginal) => {
  const Context = createContext<Dropdown | null>(null)
  return {
    ...(await importOriginal<object>()),
    Select: ({ children, ...props }: Dropdown & { children: never }) => (
      <Context.Provider value={props}>{children}</Context.Provider>
    ),
    SelectTrigger: (props: { 'aria-label'?: string }) => {
      const dropdown = useContext(Context)
      return (
        <select
          aria-label={props['aria-label']}
          value={dropdown?.value}
          disabled={dropdown?.disabled}
          onChange={(e) => dropdown?.onValueChange(e.currentTarget.value)}
        >
          {dropdown?.items.map((item) => (
            <option key={item.value} value={item.value}>
              {item.label}
            </option>
          ))}
        </select>
      )
    },
    SelectContent: () => null,
  }
})

const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
  answers: {} as Record<string, (payload: never) => unknown>,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: async (fn: string, payload?: unknown) => {
      engine.calls.push([fn, payload])
      const answer = engine.answers[fn]
      if (!answer) throw new Error('no engine in tests')
      return answer(payload as never)
    },
    on: () => () => {},
    observe: () => () => {},
  }),
}))

import { ProjectDialog } from './ProjectDialog'

const UPDATE = 'harness::projects::update'
const CREATE = 'harness::projects::create'
const SET = 'harness::chat-settings::set'

const web: ChatProject = {
  id: 'prj_web',
  name: 'web',
  color: 'blue',
  folders: ['/home/u/web'],
  created_at_ms: 0,
  updated_at_ms: 0,
  tools: { skills: { zebra: false } },
}
const settings = (tools?: object) => ({
  descriptions: { agent_writes: true },
  ...(tools ? { tools } : {}),
})
const skill = (name: string) => ({
  id: name,
  name,
  title: '',
  description: '',
  modified_at: '',
  disable_model_invocation: false,
  source: { kind: 'global' },
})

let root: Root | null = null
let host: HTMLElement | null = null
const onOpenChange = vi.fn()

async function flush() {
  await act(async () => {
    for (let i = 0; i < 15; i++) await Promise.resolve()
  })
}

async function render(project: ChatProject | null = web, open = true) {
  if (!root) {
    host = document.body.appendChild(document.createElement('div'))
    root = createRoot(host)
  }
  act(() =>
    root?.render(
      <TooltipProvider delay={0}>
        <ProjectDialog
          open={open}
          onOpenChange={onOpenChange}
          project={project}
          projects={project ? [project] : []}
          conversations={[]}
          initialFolders={['/home/u/new']}
        />
      </TooltipProvider>,
    ),
  )
  await flush()
}

const section = () =>
  document.querySelector<HTMLElement>('[data-project-tools]')
const press = async (text: string) => {
  const button = [...document.querySelectorAll('button')].find(
    (b) => b.textContent?.trim() === text,
  )
  expect(button, text).toBeDefined()
  act(() => button?.click())
  await flush()
}
const dropdown = (name: string) =>
  document.querySelector<HTMLSelectElement>(`select[aria-label^="${name}, "]`)
const labels = (name: string) =>
  [...(dropdown(name)?.options ?? [])].map((o) => o.textContent)
const choose = (name: string, choice: string) => {
  const select = dropdown(name)
  if (!select) throw new Error(`no row for ${name}`)
  act(() => {
    select.value = choice
    select.dispatchEvent(new Event('change', { bubbles: true }))
  })
}
const typeName = (text: string) => {
  const input = document.querySelector<HTMLInputElement>(
    'input[name="project-name"]',
  )
  act(() => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, text)
    input?.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
/** The function's answer, held back until the test gives it. */
const hold = (fn: string) => {
  const held = {
    resolve: (_: unknown) => {},
    reject: (_: unknown) => {},
  }
  engine.answers[fn] = () =>
    new Promise((resolve, reject) => {
      held.resolve = resolve
      held.reject = reject
    })
  return held
}
const sent = (...fns: string[]) =>
  engine.calls.filter(([fn]) => fns.includes(fn))

beforeEach(() => {
  engine.calls.length = 0
  onOpenChange.mockReset()
  const write = (payload: Partial<ChatProject>) => ({
    project: { ...web, ...payload, id: payload.id ?? 'prj_new' },
    moved: 0,
  })
  engine.answers = {
    'directory::skills::list': () => ({
      skills: ['alpha', 'zebra'].map(skill),
    }),
    'mcp-client::servers::list': () => ({
      servers: [{ name: 'linear', target: 'https://l', state: 'ready' }],
    }),
    [UPDATE]: write,
    [CREATE]: write,
    [SET]: () => ({ settings: settings({ servers: { linear: false } }) }),
  }
  setChatCapabilitiesForTests({ projects: true, chatSettings: true })
  seedChatProjectsForTests([web], 1, ['skills', 'servers'])
  seedChatSettingsForTests(settings())
})

afterEach(() => {
  act(() => root?.unmount())
  host?.remove()
  root = null
  setChatCapabilitiesForTests(null)
  seedChatProjectsForTests(null)
  resetChatSettingsForTests()
})

describe("the project's skills and servers", () => {
  it('is absent on a harness that cannot switch them', async () => {
    seedChatProjectsForTests([web])
    await render()
    expect(section()).toBeNull()
  })

  it('says how many differ, and shows those first', async () => {
    await render()
    expect(section()?.textContent).toContain('1 skill has its own switch here.')
    // Closed, nothing is read.
    expect(sent('directory::skills::list')).toEqual([])
    await press('Show')
    const rows = [...document.querySelectorAll('[data-tool-row]')]
    expect(rows.map((row) => row.getAttribute('data-tool-row'))).toEqual([
      'skills:zebra',
      'skills:alpha',
      'servers:linear',
    ])
    expect(dropdown('zebra')?.value).toBe('off')
  })

  it('names what everywhere is now, and offers "only" where that is on', async () => {
    seedChatSettingsForTests(settings({ skills: { alpha: false } }))
    await render()
    await press('Show')
    expect(labels('alpha')).toEqual([
      'As everywhere (off)',
      'On here',
      'Off here',
    ])
    expect(labels('linear')).toEqual([
      'As everywhere (on)',
      'On here',
      'Off here',
      'Only in this project',
    ])
  })

  // Prevents: a server that is off for all of iii looks as if it were on.
  it('offers no choice for a server that is off for all of iii', async () => {
    engine.answers['mcp-client::servers::list'] = () => ({
      servers: [{ name: 'linear', target: 'https://l', state: 'disabled' }],
    })
    await render()
    await press('Show')
    expect(dropdown('linear')?.disabled).toBe(true)
    expect(labels('linear')).toEqual(['Off in all of iii'])
    expect(section()?.textContent).toContain(
      'Turned off on the MCP client page, for all of iii.',
    )
    expect(section()?.querySelector('a')?.target).toBe('_blank')
  })

  it('sends the names that were chosen, whatever was stored', async () => {
    await render()
    await press('Show')
    choose('zebra', 'inherit')
    choose('linear', 'off')
    choose('alpha', 'off')
    choose('alpha', 'inherit')
    expect(section()?.textContent).toContain(
      '1 MCP server has its own switch here.',
    )
    await press('Save')
    expect(sent(UPDATE, SET)).toEqual([
      [
        UPDATE,
        {
          id: 'prj_web',
          tools: {
            skills: { zebra: null, alpha: null },
            servers: { linear: false },
          },
        },
      ],
    ])
    expect(onOpenChange).toHaveBeenCalledWith(false)
  })

  it('leaves the switches out when none changed', async () => {
    await render()
    await press('Save')
    expect(sent(UPDATE)).toEqual([[UPDATE, { id: 'prj_web' }]])
  })

  it('only here: says what it does, then on here first and off everywhere else', async () => {
    await render()
    await press('Show')
    choose('linear', 'only')
    expect(section()?.textContent).toContain(
      'Saving switches it off in every other project',
    )
    await press('Save')
    expect(sent(UPDATE, SET)).toEqual([
      [UPDATE, { id: 'prj_web', tools: { servers: { linear: true } } }],
      [SET, { patch: { tools: { servers: { linear: false } } } }],
    ])
    expect(onOpenChange).toHaveBeenCalledWith(false)
  })

  it('stays open when the second write fails; Try again finishes a new project', async () => {
    const works = engine.answers[SET]
    engine.answers[SET] = () => {
      throw new Error('The disk is full')
    }
    await render(null)
    typeName('fresh')
    await press('Show')
    choose('linear', 'only')
    await press('Create project')
    expect(onOpenChange).not.toHaveBeenCalled()
    expect(section()?.querySelector('[role="alert"]')?.textContent).toBe(
      'The project is saved. Still on everywhere: “linear”. The disk is full',
    )
    engine.answers[SET] = works
    await press('Try again')
    // The project was not created twice.
    expect(sent(CREATE)).toHaveLength(1)
    expect(sent(CREATE)[0][1]).toMatchObject({
      tools: { servers: { linear: true } },
    })
    expect(sent(SET)).toHaveLength(2)
    expect(onOpenChange).toHaveBeenCalledWith(false)
    // Nor written again: only the second write was left.
    expect(sent(UPDATE)).toHaveLength(0)
  })

  it('a change after that saves the project again, and a failure there keeps what is still on', async () => {
    engine.answers[SET] = () => {
      throw new Error('The disk is full')
    }
    await render(null)
    typeName('fresh')
    await press('Show')
    choose('linear', 'only')
    await press('Create project')
    engine.answers[UPDATE] = () => {
      throw new Error('No answer')
    }
    typeName('fresher')
    await press('Save')
    expect(sent(UPDATE)).toHaveLength(1)
    expect(sent(SET)).toHaveLength(1)
    expect(section()?.textContent).toContain('Still on everywhere: “linear”.')
  })

  it('another tool chosen then leaves what is still on, the same one settles it', async () => {
    engine.answers[SET] = () => {
      throw new Error('The disk is full')
    }
    await render()
    await press('Show')
    choose('linear', 'only')
    await press('Save')
    const still = 'Still on everywhere: “linear”.'
    expect(section()?.textContent).toContain(still)
    engine.answers[UPDATE] = () => {
      throw new Error('No answer')
    }
    choose('alpha', 'off')
    expect(section()?.textContent).toContain(still)
    await press('Save')
    expect(sent(UPDATE)).toHaveLength(2)
    expect(section()?.textContent).toContain(still)
    choose('linear', 'on')
    expect(section()?.textContent).not.toContain('Still on everywhere')
  })

  it('stays open, and takes no other choice, until the second write has answered', async () => {
    const second = hold(SET)
    await render()
    await press('Show')
    choose('linear', 'only')
    await press('Save')
    expect(dropdown('linear')?.disabled).toBe(true)
    await press('Cancel')
    expect(onOpenChange).not.toHaveBeenCalled()
    second.reject(new Error('The disk is full'))
    await flush()
    expect(section()?.textContent).toContain('Still on everywhere: “linear”.')
    await press('Cancel')
    expect(onOpenChange).toHaveBeenCalledWith(false)
  })

  it('a late failure leaves the next opening alone', async () => {
    const second = hold(SET)
    await render()
    await press('Show')
    choose('linear', 'only')
    await press('Save')
    await render(web, false)
    await render(null)
    second.reject(new Error('The disk is full'))
    await flush()
    expect(section()?.querySelector('[role="alert"]')).toBeNull()
    typeName('fresh')
    await press('Create project')
    // A project of its own, and the saved one is written once.
    expect(sent(CREATE)).toHaveLength(1)
    expect(sent(UPDATE)).toHaveLength(1)
  })

  it('a late success does not close the next opening, nor does a late first failure mark it', async () => {
    const second = hold(SET)
    await render()
    await press('Show')
    choose('linear', 'only')
    await press('Save')
    await render(web, false)
    await render(null)
    second.resolve({ settings: settings() })
    await flush()
    expect(onOpenChange).not.toHaveBeenCalled()

    const first = hold(CREATE)
    typeName('fresh')
    await press('Create project')
    await render(null, false)
    await render()
    first.reject({ code: 'name_taken', message: 'taken' })
    await flush()
    expect(document.querySelector('[role="alert"]')).toBeNull()
  })

  it('says why "only" is missing until the general settings are read', async () => {
    const get = 'harness::chat-settings::get'
    seedChatSettingsForTests(null)
    const reading = hold(get)
    await render()
    await press('Show')
    expect(section()?.textContent).toContain(
      'Reading the settings for every project…',
    )
    expect(labels('linear')).toEqual(['As everywhere', 'On here', 'Off here'])
    reading.reject(new Error('gone'))
    await flush()
    expect(section()?.textContent).toContain(
      'could not be read, so “Only in this project” is missing.',
    )
    engine.answers[get] = () => ({ settings: settings() })
    await press('Try again')
    expect(labels('linear')).toContain('Only in this project')
    expect(section()?.textContent).not.toContain('could not be read')
  })

  it('does not claim more than it knows after a timeout', async () => {
    engine.answers[SET] = () => {
      throw { code: 'TIMEOUT', message: 'Invocation timeout' }
    }
    await render()
    await press('Show')
    choose('linear', 'only')
    await press('Save')
    expect(section()?.querySelector('[role="alert"]')?.textContent).toBe(
      "The project is saved. It isn't certain that “linear” is off everywhere else.",
    )
  })

  it('tells a skill from a server of the same name', async () => {
    engine.answers['mcp-client::servers::list'] = () => ({
      servers: [{ name: 'alpha', target: 'https://a', state: 'ready' }],
    })
    await render()
    await press('Show')
    expect(
      [...document.querySelectorAll('select[aria-label^="alpha, "]')].map((s) =>
        s.getAttribute('aria-label'),
      ),
    ).toEqual([
      'alpha, skill: in this project',
      'alpha, MCP server: in this project',
    ])
  })

  it('has a status only in a row that has or had something to say', async () => {
    await render()
    await press('Show')
    const statuses = () =>
      document.querySelectorAll('[data-tool-row] [role="status"]')
    expect(statuses()).toHaveLength(0)
    choose('linear', 'only')
    expect(statuses()).toHaveLength(1)
    choose('linear', 'off')
    expect(statuses()).toHaveLength(1)
    expect(statuses()[0].textContent).toBe('')
  })
})
