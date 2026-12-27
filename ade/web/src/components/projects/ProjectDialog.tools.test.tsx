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

async function render(project: ChatProject | null = web) {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  act(() =>
    root?.render(
      <TooltipProvider delay={0}>
        <ProjectDialog
          open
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
  document.querySelector<HTMLSelectElement>(
    `select[aria-label="${name} in this project"]`,
  )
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
    expect(section()?.textContent).toContain('1 skill differs here.')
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

  it('sends only the names that changed', async () => {
    await render()
    await press('Show')
    choose('zebra', 'inherit')
    choose('linear', 'off')
    choose('alpha', 'off')
    choose('alpha', 'inherit')
    expect(section()?.textContent).toContain('1 MCP server differs here.')
    await press('Save')
    expect(sent(UPDATE, SET)).toEqual([
      [
        UPDATE,
        {
          id: 'prj_web',
          tools: { skills: { zebra: null }, servers: { linear: false } },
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
    const name = document.querySelector<HTMLInputElement>(
      'input[name="project-name"]',
    )
    act(() => {
      Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        'value',
      )?.set?.call(name, 'fresh')
      name?.dispatchEvent(new Event('input', { bubbles: true }))
    })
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
  })
})
