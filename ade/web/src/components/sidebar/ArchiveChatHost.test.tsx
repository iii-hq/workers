// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { ChatProject } from '@/lib/backend/projects'
import {
  allowScripts,
  forgetAllowedHereForTests,
  isAllowed,
} from '@/lib/project-scripts'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  /** What git says about the chat's folder. */
  git: { exit_code: 0, stdout: '' } as {
    exit_code: number | null
    stdout: string
  },
  start: vi.fn(),
  runs: [] as object[],
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => mocks.git }),
}))
vi.mock('@/lib/script-runs', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  startScript: mocks.start,
  scriptRunsOf: () => mocks.runs,
}))

import {
  archiveChat as archiveElsewhere,
  isChatArchived,
} from '@/lib/chat-list-arrangement'
import {
  loadPinnedConversationIds,
  savePinnedConversationIds,
} from '@/lib/pinned-conversations'
import {
  ArchiveChatHost,
  PROJECTS_WAIT_MS,
  projectsToArchiveBy,
  worksIn,
} from './ArchiveChatHost'
import { requestArchiveChat } from './archive-chat-request'

const shop = { id: 'p', folders: ['/w/shop'] }

const TREE = '/w/shop.chat-1'
const tidy = {
  id: 'tidy',
  name: 'Tidy',
  command: 'docker compose down',
  on_done: true,
}
const project = (scripts: object[]) =>
  ({
    id: 'p',
    name: 'Shop',
    folders: ['/w/shop'],
    scripts,
  }) as unknown as ChatProject
const chat = (id: string, over: Partial<Conversation> = {}) =>
  ({
    id,
    title: id,
    projectId: 'p',
    workingDir: TREE,
    status: 'idle',
    messages: [],
    ...over,
  }) as Conversation

let root: Root
let host: HTMLDivElement
const onOpenChat = vi.fn()

async function show(
  chats: Conversation[],
  scripts: object[] | 'none' | null = [tidy],
) {
  await act(async () =>
    root.render(
      <ArchiveChatHost
        chats={chats}
        projects={Array.isArray(scripts) ? [project(scripts)] : scripts}
        onOpenChat={onOpenChat}
      />,
    ),
  )
}
async function archiveChat(chats = [chat('c')], scripts: object[] = [tidy]) {
  await show(chats, scripts)
  await act(async () => requestArchiveChat('c'))
}
const archived = () => isChatArchived('c')
const dialog = () =>
  document.querySelector('[role="alertdialog"]')?.textContent ?? ''
const press = (label: string) =>
  act(async () =>
    [...document.querySelectorAll('button')]
      .find((button) => button.textContent === label)
      ?.click(),
  )

/** Long enough after the last answer that a click is no second one. */
let clock = 1e9
const later = () => {
  clock += 10_000
  vi.spyOn(performance, 'now').mockReturnValue(clock)
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  forgetAllowedHereForTests()
  mocks.git = {
    exit_code: 0,
    stdout: `${TREE}\n/w/shop/.git\n/w/shop/.git/worktrees/1\n\n`,
  }
  mocks.runs = []
  mocks.start.mockReturnValue({ jobId: 'j', ended: new Promise(() => {}) })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

it('archives at once where no script is for the end, and unpins', async () => {
  savePinnedConversationIds(['c', 'other'])
  await archiveChat([chat('c')], [{ ...tidy, on_done: false }])
  expect(archived()).toBe(true)
  expect(loadPinnedConversationIds()).toEqual(['other'])
  expect(mocks.start).not.toHaveBeenCalled()
})

it("runs none in the project's own checkout, nor in a worktree that is its folder", async () => {
  allowScripts(shop, [tidy])
  mocks.git = {
    exit_code: 0,
    stdout: '/w/shop\n/w/shop/.git\n/w/shop/.git\n\n',
  }
  await archiveChat([chat('c', { workingDir: '/w/shop' })])
  expect(archived()).toBe(true)
  mocks.git = {
    exit_code: 0,
    stdout: '/w/shop\n/w/main/.git\n/w/main/.git/worktrees/shop\n\n',
  }
  await show([chat('d', { workingDir: '/w/shop' })])
  await act(async () => requestArchiveChat('d'))
  expect(isChatArchived('d')).toBe(true)
  expect(mocks.start).not.toHaveBeenCalled()
})

it('shows a command nobody allowed, and runs it on a yes', async () => {
  // Else the chat's row would ask once more, in a chat that is put away.
  const allowed: boolean[] = []
  mocks.start.mockImplementation(() => {
    allowed.push(isAllowed(shop, tidy))
    return { jobId: 'j', ended: new Promise(() => {}) }
  })
  await archiveChat()
  expect(dialog()).toContain('docker compose down')
  expect(dialog()).not.toContain('by itself')
  expect(archived()).toBe(false)
  await press('Run and archive')
  expect(archived()).toBe(true)
  expect(allowed).toEqual([true])
  const [run] = mocks.start.mock.calls[0] ?? []
  expect(run).toMatchObject({ chatId: 'c', project: shop, script: tidy })
  expect(await run.place()).toMatchObject({
    cwd: TREE,
    env: { III_PROJECT_DIR: '/w/shop', III_WORKTREE_DIR: TREE },
  })
})

it("archives the list's own way, which can be undone, once it was answered", async () => {
  const way = vi.fn()
  await show([chat('c')])
  await act(async () => requestArchiveChat('c', way))
  expect(way).not.toHaveBeenCalled()
  await press('Archive only')
  expect(way).toHaveBeenCalledTimes(1)
  // Nothing beside it: the list does all of it.
  expect(archived()).toBe(false)
  expect(mocks.start).not.toHaveBeenCalled()
})

it('takes no answer to one question for the next one', async () => {
  const yes = () =>
    [...document.querySelectorAll('button')].find(
      (button) => button.textContent === 'Run and archive',
    )
  await show([
    chat('c', { title: 'First' }),
    chat('d', { title: 'Second', workingDir: '/w/shop.chat-2' }),
  ])
  await act(async () => {
    requestArchiveChat('c')
    requestArchiveChat('d')
  })
  expect(dialog()).toContain('“First”')
  const first = yes()
  first?.focus()
  await act(async () => first?.click())
  expect(dialog()).toContain('“Second”')
  expect(yes()).not.toBe(first)
  // The second click of a double-click, wherever it lands.
  await act(async () => yes()?.click())
  expect(isChatArchived('d')).toBe(false)
  expect(mocks.start).toHaveBeenCalledTimes(1)
  await vi.waitFor(() =>
    expect(document.activeElement?.textContent).toBe('Cancel'),
  )
})

it('runs nothing for a chat that another tab archived while it asked', async () => {
  await archiveChat()
  archiveElsewhere('c', true)
  await press('Run and archive')
  expect(mocks.start).not.toHaveBeenCalled()
  expect(dialog()).toBe('')
})

it('waits for the projects, and says so when they do not come', async () => {
  vi.useFakeTimers()
  try {
    await show([chat('c'), chat('d')], null)
    await act(async () => requestArchiveChat('c'))
    expect(archived()).toBe(false)
    await show([chat('c'), chat('d')])
    expect(dialog()).toContain('Run Tidy and archive?')
    await press('Archive only')
    await show([chat('c'), chat('d')], null)
    await act(async () => requestArchiveChat('d'))
    await act(async () => vi.advanceTimersByTime(PROJECTS_WAIT_MS))
    expect(dialog()).toContain("The projects couldn't be read")
    expect(isChatArchived('d')).toBe(false)
    await press('Archive')
    expect(isChatArchived('d')).toBe(true)
  } finally {
    vi.useRealTimers()
  }
})

it('does not take a harness that went away for one without projects', async () => {
  vi.useFakeTimers()
  try {
    // One that never had any, and a chat that belongs to none.
    await show([chat('c', { projectId: undefined }), chat('d')], 'none')
    await act(async () => requestArchiveChat('c'))
    expect(archived()).toBe(true)
    await act(async () => requestArchiveChat('d'))
    expect(isChatArchived('d')).toBe(false)
    await act(async () => vi.advanceTimersByTime(PROJECTS_WAIT_MS))
    expect(dialog()).toContain("The projects couldn't be read")
    await press('Cancel')
    // It comes back in time, for a chat that is known by its folder only.
    const byFolder = chat('e', { projectId: undefined, workingDir: '/w/shop' })
    await show([byFolder])
    await show([byFolder], 'none')
    await act(async () => requestArchiveChat('e'))
    expect(isChatArchived('e')).toBe(false)
    await show([byFolder], [])
    expect(isChatArchived('e')).toBe(true)
  } finally {
    vi.useRealTimers()
  }
})

it('tells projects that are read from none, and from not read', () => {
  const state = { available: true, loaded: true, error: null, projects: [] }
  expect(projectsToArchiveBy(false, state)).toBeNull()
  expect(projectsToArchiveBy(true, { ...state, loaded: false })).toBeNull()
  expect(projectsToArchiveBy(true, { ...state, error: 'gone' })).toBeNull()
  expect(projectsToArchiveBy(true, state)).toEqual([])
  expect(projectsToArchiveBy(true, { ...state, available: false })).toBe('none')
})

it('says that nobody knows how a lost one ended, with no button in the way', async () => {
  allowScripts(shop, [tidy])
  mocks.runs = [{ scriptId: 'tidy', name: 'Tidy', state: 'lost' }]
  mocks.start.mockReturnValue({ jobId: 'j', ended: Promise.resolve() })
  await archiveChat()
  expect(dialog()).toContain('Nobody knows how Tidy ended')
  await vi.waitFor(() =>
    expect(document.activeElement?.tagName).toBe('SECTION'),
  )
})

it('says when else the yes lets it run', async () => {
  await archiveChat([chat('c')], [{ ...tidy, on_worktree_create: true }])
  expect(dialog()).toContain('it also runs by itself in each new worktree')
})

it('archives without it, or not at all, when the person says so', async () => {
  await archiveChat()
  await press('Cancel')
  expect(archived()).toBe(false)
  await act(async () => requestArchiveChat('c'))
  later()
  await press('Archive only')
  expect(archived()).toBe(true)
  expect(mocks.start).not.toHaveBeenCalled()
  expect(isAllowed(shop, tidy)).toBe(false)
})

it('never takes a chat back that another window archived meanwhile, and asks once', async () => {
  await show([chat('c')])
  await act(async () => {
    requestArchiveChat('c')
    requestArchiveChat('c')
  })
  archiveElsewhere('c', true)
  await press('Archive only')
  expect(archived()).toBe(true)
  expect(dialog()).toBe('')
})

it('looks again after the question who works there', async () => {
  await archiveChat()
  await show([chat('c', { status: 'working' })])
  await press('Run and archive')
  expect(mocks.start).not.toHaveBeenCalled()
  expect(dialog()).toContain('An agent still works in this worktree')
  // The second click of a double-click.
  await press('Archive')
  expect(archived()).toBe(false)
  later()
  await press('Archive')
  expect(archived()).toBe(true)
})

it('does not run while another chat works there, and says so', async () => {
  allowScripts(shop, [tidy])
  await archiveChat([chat('c'), chat('other')])
  expect(dialog()).toContain('Another chat works in this worktree')
  await press('Cancel')
  expect(archived()).toBe(false)
  expect(mocks.start).not.toHaveBeenCalled()
})

it('says so when it runs in the chat already, and when git does not answer', async () => {
  allowScripts(shop, [tidy])
  mocks.start.mockReturnValue(null)
  await archiveChat()
  expect(dialog()).toContain('It runs in this chat already')
  await press('Cancel')
  expect(archived()).toBe(false)
  mocks.git = { exit_code: null, stdout: '' }
  await act(async () => requestArchiveChat('c'))
  expect(dialog()).toContain("It couldn't be found out")
  later()
  await press('Archive')
  expect(archived()).toBe(true)
})

it.each(['failed', 'stopped'])(
  'asks nothing for an allowed one, and says so when it %s, behind an open question',
  async (state) => {
    allowScripts(shop, [tidy])
    let end = () => {}
    mocks.start.mockReturnValue({
      jobId: 'j',
      ended: new Promise<void>((resolve) => {
        end = resolve
      }),
    })
    await archiveChat([chat('c'), chat('d', { workingDir: '/w/shop.chat-2' })])
    expect(archived()).toBe(true)
    expect(dialog()).toBe('')
    localStorage.removeItem('iii-allowed-scripts')
    forgetAllowedHereForTests()
    mocks.git.stdout =
      '/w/shop.chat-2\n/w/shop/.git\n/w/shop/.git/worktrees/2\n\n'
    await act(async () => requestArchiveChat('d'))
    mocks.runs = [
      { scriptId: 'tidy', name: 'Tidy', state, output: 'no such container' },
    ]
    await act(async () => end())
    expect(dialog()).toContain('Run Tidy and archive?')
    await press('Archive only')
    expect(isChatArchived('d')).toBe(true)
    expect(dialog()).toContain("Tidy didn't go through")
    expect(dialog()).toContain('no such container')
    await press('Open the chat')
    expect(onOpenChat).toHaveBeenCalledWith('c')
  },
)

it("counts neither archived chats nor the chat's own sub-agents, unless one runs", () => {
  const ending = {
    chat: chat('c'),
    place: { cwd: TREE, worktree: TREE, env: {} },
  }
  const child = chat('child', { parentId: 'c' })
  const old = chat('old')
  const beside = chat('beside', { workingDir: `${TREE}0` })
  const all = [ending.chat, child, old, beside]
  expect(worksIn(ending, all, (id) => id === 'old')).toBeNull()
  expect(worksIn(ending, all, () => false)).toBe('chat')
  const running = [{ ...child, status: 'working' as const }]
  expect(worksIn(ending, running, () => false)).toBe('agent')
})
