// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, createRef } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { CONSOLE_CONFIG_QUERY_KEY } from '@/hooks/lib/console-config-writer'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import type { ChatProject } from '@/lib/backend/projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  onComposerAttach,
  onComposerFocusRequest,
  onComposerInsert,
  registerComposer,
} from '@/lib/composer-insert'
import { loadNewChatNoProject, saveNewChatNoProject } from '@/lib/storage'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  phone: false,
  folders: [] as { path: string; name: string; last_used_at: number }[],
  validate: vi.fn(),
}))
vi.mock('@/hooks/use-media-query', () => ({
  useMediaQuery: () => mocks.phone,
}))
vi.mock('@/lib/backend/folders', () => ({
  cachedSavedFolders: () => mocks.folders,
  listSavedFolders: async () => mocks.folders,
}))
vi.mock('@/lib/working-dir', async (original) => ({
  ...(await original<typeof import('@/lib/working-dir')>()),
  validateWorkspaceDir: mocks.validate,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    throw new Error('no engine in tests')
  },
}))

import { AskProject, type AskProjectHandle } from './AskProject'

const project = (id: string, ...folders: string[]): ChatProject => ({
  id,
  name: id,
  color: 'teal',
  folders,
  created_at_ms: 1,
  updated_at_ms: 1,
})
const web = project('web', '/w/web')
const api = project('api', '/w/api')

let root: Root
let chat: Conversation
let offs: (() => void)[]
const handle = createRef<AskProjectHandle>()
const onWorkingDir = vi.fn()
const onNoProject = vi.fn()
const onMoveToProject = vi.fn(async () => {})
const onOpenDialog = vi.fn()
const focused = vi.fn()
const inserted = vi.fn()
const attached = vi.fn()

async function mount(projects: ChatProject[], setting: 'ask' | 'last' = 'ask') {
  seedChatProjectsForTests(projects)
  const queries = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  })
  queries.setQueryData(CONSOLE_CONFIG_QUERY_KEY, {
    newChat: { project: setting },
  })
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider>
          <AskProject
            ref={handle}
            conversations={[chat]}
            onWorkingDir={onWorkingDir}
            onNoProject={onNoProject}
            onMoveToProject={onMoveToProject}
            onOpenDialog={onOpenDialog}
          />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
}

async function ask(chatId: string | null = 'chat') {
  let asked: boolean | undefined
  await act(async () => {
    asked = handle.current?.ask(chatId)
  })
  return asked
}
const field = () =>
  document.querySelector<HTMLInputElement>('input[role="combobox"]')
const rows = () =>
  [...document.querySelectorAll<HTMLElement>('[role="option"]')].map(
    (row) => row.querySelector('span span')?.textContent,
  )
const lit = () =>
  document.querySelector('[role="option"][data-highlighted] span span')
    ?.textContent
const press = (key: string) =>
  act(async () => {
    field()?.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })
async function type(text: string) {
  const input = field() as HTMLInputElement
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  await act(async () => {
    setter?.call(input, text)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}
const choose = (name: string) =>
  act(async () => {
    ;[...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find((row) => row.textContent?.includes(name))
      ?.click()
  })

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  mocks.phone = false
  mocks.folders = [
    { path: '/w/api', name: 'api', last_used_at: 9 },
    { path: '/w/notes', name: 'notes', last_used_at: 3 },
  ]
  mocks.validate.mockImplementation(async (path: string) => ({
    ok: true,
    path,
  }))
  setChatCapabilitiesForTests({ projects: true, folders: true })
  chat = {
    id: 'chat',
    title: 'New chat',
    model: null,
    messages: [],
    draft: true,
    workingDir: '/w/api',
    createdAt: 1,
    updatedAt: 1,
  }
  offs = [
    registerComposer('composer', 'chat'),
    onComposerFocusRequest(focused, 'composer'),
    onComposerInsert(inserted, 'composer'),
    onComposerAttach(attached, 'composer'),
  ]
})
afterEach(async () => {
  await act(async () => root.unmount())
  for (const off of offs) off()
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

describe('a new chat asks for its project', () => {
  it('marks the last used one; one Enter takes it and the composer has the caret', async () => {
    await mount([web, api])
    expect(await ask()).toBe(true)
    expect(document.activeElement).toBe(field())
    expect(rows()).toEqual(['api', 'web', 'notes', 'No project'])
    expect(lit()).toBe('api')
    await press('Enter')
    expect(field()).toBeNull()
    expect(focused).toHaveBeenCalled()
    expect(onNoProject).not.toHaveBeenCalled()
    // Already there: nothing about the chat is touched.
    expect(onWorkingDir).not.toHaveBeenCalled()
  })

  it.each([
    ['one project', [api]],
    ['no project', []],
  ])('does not ask with %s', async (_name, projects) => {
    await mount(projects)
    expect(await ask()).toBe(false)
    expect(field()).toBeNull()
  })

  it('does not ask when the setting says never', async () => {
    await mount([web, api], 'last')
    expect(await ask()).toBe(false)
  })

  it('searches with the letters typed, and Enter takes the best match', async () => {
    await mount([web, api])
    await ask()
    await type('we')
    expect(rows()).toEqual(['web', 'No project'])
    await press('Enter')
    expect(onWorkingDir).toHaveBeenCalledWith('chat', '/w/web')
  })

  it('takes nothing on Enter when nothing matches', async () => {
    await mount([web, api])
    await ask()
    await type('zzz')
    expect(document.body.textContent).toContain('No matching projects')
    await press('Enter')
    expect(field()).not.toBeNull()
    expect(field()?.getAttribute('aria-activedescendant')).toBeNull()
    expect(onNoProject).not.toHaveBeenCalled()
    await press('ArrowDown')
    await press('Enter')
    expect(onNoProject).toHaveBeenCalledWith('chat')
  })

  it('takes the marked one on Escape, whatever was typed', async () => {
    await mount([web, api])
    await ask()
    await type('we')
    await press('Escape')
    expect(field()).toBeNull()
    expect(onNoProject).not.toHaveBeenCalled()
    expect(onWorkingDir).not.toHaveBeenCalled()
    expect(focused).toHaveBeenCalled()
  })

  it('puts pasted text and files into the message, not into the search', async () => {
    await mount([web, api])
    await ask()
    const file = new File(['x'], 'shot.png')
    const paste = new Event('paste', { bubbles: true, cancelable: true })
    Object.assign(paste, {
      clipboardData: { getData: () => 'a stack trace', files: [file] },
    })
    await act(async () => field()?.dispatchEvent(paste))
    expect(paste.defaultPrevented).toBe(true)
    expect(field()?.value).toBe('')
    expect(document.querySelector('[role="status"]')?.textContent).toContain(
      'goes into your message',
    )
    await press('Enter')
    expect(inserted).toHaveBeenCalledWith(
      expect.objectContaining({ text: 'a stack trace', submit: false }),
    )
    expect(attached).toHaveBeenCalledWith([file])
  })

  it('"No project" only marks the next list', async () => {
    await mount([web, api])
    await ask()
    await choose('No project')
    expect(onNoProject).toHaveBeenCalledWith('chat')
    expect(loadNewChatNoProject()).toBe(true)
    await ask()
    expect(lit()).toBe('No project')
    expect(rows().filter((name) => name === 'No project')).toHaveLength(1)
  })

  it('hands the quick dialog the project, the text and the files', async () => {
    await mount([web, api])
    await ask(null)
    await choose('web')
    expect(onOpenDialog).toHaveBeenCalledWith({
      workingDir: '/w/web',
      noProject: false,
      text: '',
      files: [],
    })
    expect(onWorkingDir).not.toHaveBeenCalled()
  })

  it('asks for a folder on a harness without projects', async () => {
    setChatCapabilitiesForTests({ projects: false })
    await mount([])
    expect(await ask()).toBe(true)
    expect(rows()).toEqual(['api', 'notes', 'No project'])
  })
})

describe('a project that goes away', () => {
  it('leaves the open list', async () => {
    await mount([web, api])
    await ask()
    await act(async () => seedChatProjectsForTests([web], 2))
    // Its folder is still one the person used, so it stands under Folders.
    expect([
      ...document.querySelectorAll('[role="option"] [data-project-color]'),
    ]).toHaveLength(1)
    await press('Enter')
    expect(onMoveToProject).not.toHaveBeenCalled()
  })

  it('is said when it was already picked', async () => {
    await mount([web, api])
    await ask()
    await choose('web')
    await act(async () => seedChatProjectsForTests([api], 2))
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'The project “web” was deleted.',
    )
    expect(onNoProject).not.toHaveBeenCalled()
  })

  it('is said when its folder is gone', async () => {
    mocks.validate.mockResolvedValue({ ok: false, error: 'gone', code: 'S211' })
    await mount([web, api])
    await ask()
    await press('Enter')
    expect(document.querySelector('[role="alert"]')?.textContent).toContain(
      'The folder of “api” is gone.',
    )
  })
})

describe('on a phone', () => {
  it('is a sheet that brings no keyboard up until a project is picked', async () => {
    mocks.phone = true
    await mount([web, api])
    await ask()
    expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
      'Which project is this chat for?',
    )
    expect(document.activeElement).not.toBe(field())
    // A phone shows its keyboard only for a focus inside the tap itself, while
    // the sheet is still on its way out.
    const running = { finished: new Promise(() => {}), pending: false }
    Object.assign(Element.prototype, { getAnimations: () => [running] })
    offs.push(() => Reflect.deleteProperty(Element.prototype, 'getAnimations'))
    let duringTheTap = 0
    await act(async () => {
      const row = [
        ...document.querySelectorAll<HTMLElement>('[role="option"]'),
      ].find((option) => option.textContent?.includes('web'))
      row?.click()
      duringTheTap = focused.mock.calls.length
    })
    expect(duringTheTap).toBe(1)
    expect(onWorkingDir).toHaveBeenCalledWith('chat', '/w/web')
  })
})

it('draws 200 projects and finds one of them quickly', async () => {
  saveNewChatNoProject(false)
  await mount(
    Array.from({ length: 200 }, (_, i) => project(`p${i}`, `/w/p${i}`)),
  )
  await ask()
  expect(rows()).toHaveLength(203)
  await type('p199')
  expect(rows()).toEqual(['p199', 'No project'])
})
