// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, useSyncExternalStore } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({
  useConversationsCtx: vi.fn(),
  validateWorkspaceDir: vi.fn(),
}))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
  useConversationsCtxOptional: () => null,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', async (original) => ({
  ...(await original<typeof import('@/hooks/use-media-query')>()),
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: ({
    onCreate,
    onCreateInProject,
  }: {
    onCreate: () => void
    onCreateInProject: (path: string, orNext?: boolean) => void
  }) => (
    <>
      <button type="button" data-new onClick={onCreate} />
      <button
        type="button"
        data-plus
        onClick={() => onCreateInProject('/w/web', true)}
      />
      <button
        type="button"
        data-by-name
        onClick={() => onCreateInProject('/w/web')}
      />
    </>
  ),
}))
vi.mock('./ChatView', () => ({ ChatView: () => <div data-chat /> }))
vi.mock('@/lib/backend/folders', async (original) => ({
  ...(await original<typeof import('@/lib/backend/folders')>()),
  listSavedFolders: async () => [],
}))
vi.mock('@/lib/working-dir', async (original) => ({
  ...(await original<typeof import('@/lib/working-dir')>()),
  validateWorkspaceDir: mocks.validateWorkspaceDir,
}))
vi.mock('@/lib/iii-client', () => ({
  // Never answers, so what a test puts in place stands.
  getIiiClient: () => new Promise(() => {}),
}))

import { PaletteFrame } from '@/components/projects/new-chat-page-test-frame'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { CONSOLE_CONFIG_QUERY_KEY } from '@/hooks/lib/console-config-writer'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { requestChatDialog, requestProjectChat } from '@/lib/chat-requests'
import { shortcutPlatform } from '@/lib/keybindings/bindings'
import { saveNewChatMode } from '@/lib/new-chat-mode'
import { leaveNewChatPage } from '@/lib/palette/new-chat-page'
import { loadNewChatNoProject, saveNewChatNoProject } from '@/lib/storage'
import { ChatPanel } from './ChatPanel'

let root: Root
let queries: QueryClient
const createNew = vi.fn((_draft?: { text: string }) => 'draft')
const setWorkingDir = vi.fn()
const setDraftText = vi.fn()
const setDraftAttachments = vi.fn()

async function mount(shellAvailable = true, extra: object = {}) {
  const draft: Conversation = {
    id: 'draft',
    title: 'New chat',
    model: null,
    messages: [],
    draft: true,
    hydrated: true,
    createdAt: 1,
    updatedAt: 1,
  }
  mocks.useConversationsCtx.mockReturnValue({
    conversations: [draft],
    activeId: 'draft',
    active: draft,
    watchConversation: () => () => {},
    createNew,
    select: vi.fn(),
    rename: vi.fn(),
    remove: vi.fn(),
    setModel: vi.fn(),
    setWorkingDir,
    chooseNoProject: vi.fn(),
    moveToProject: vi.fn(async () => {}),
    backend: { id: 'real' },
    modelOptions: [],
    catalogLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set(),
    shellAvailable,
    setThinkingLevel: vi.fn(),
    setSystemPrompt: vi.fn(),
    getDraftText: () => undefined,
    setDraftText,
    getDraftAttachments: () => undefined,
    setDraftAttachments,
    ...extra,
  })
  queries = new QueryClient()
  queries.setQueryData(CONSOLE_CONFIG_QUERY_KEY, {})
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await rerender()
}
const rerender = () =>
  act(async () =>
    root.render(
      <QueryClientProvider client={queries}>
        <TooltipProvider>
          <ChatPanel />
          <PaletteFrame />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
const list = () => document.querySelector('input[role="combobox"]')
const click = (selector: string) =>
  act(async () => document.querySelector<HTMLElement>(selector)?.click())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  mocks.validateWorkspaceDir.mockReturnValue(new Promise(() => {}))
  setChatCapabilitiesForTests({ projects: true })
  seedTwo()
})
const seedTwo = (revision = 1) =>
  seedChatProjectsForTests(
    ['web', 'api'].map((id) => ({
      id,
      name: id,
      color: 'blue' as const,
      folders: [`/w/${id}`],
      created_at_ms: 1,
      updated_at_ms: 1,
    })),
    revision,
  )
afterEach(async () => {
  await act(async () => root.unmount())
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('asks from the button', async () => {
  await mount()
  await click('[data-new]')
  expect(createNew).toHaveBeenCalledTimes(1)
  expect(list()).not.toBeNull()
})

it('asks from the shortcut and the command palette', async () => {
  await mount()
  await act(async () => requestChatDialog('new-chat'))
  expect(createNew).toHaveBeenCalledTimes(1)
  expect(list()).not.toBeNull()
})

it('asks after all when the IDE worker is found a moment later', async () => {
  await mount(false, { shellLoading: true })
  await click('[data-new]')
  expect(list()).toBeNull()
  mocks.useConversationsCtx.mockReturnValue({
    ...mocks.useConversationsCtx(),
    shellAvailable: true,
    shellLoading: false,
  })
  await rerender()
  expect(list()).not.toBeNull()
})

it('does not ask from the plus on a project', async () => {
  saveNewChatNoProject(true)
  await mount()
  await click('[data-plus]')
  expect(setWorkingDir).toHaveBeenCalledWith('draft', '/w/web')
  expect(list()).toBeNull()
  expect(loadNewChatNoProject()).toBe(false)
})

it('puts the chat a project was added for into it', async () => {
  await mount()
  await act(async () =>
    requestProjectChat({ folder: '/w/web', chatId: 'draft' }),
  )
  expect(createNew).not.toHaveBeenCalled()
  expect(setWorkingDir).toHaveBeenCalledWith('draft', '/w/web')
  // The chat it was for is gone: a new one.
  await act(async () => requestProjectChat({ folder: '/w/api', chatId: 'x' }))
  expect(createNew).toHaveBeenCalledTimes(1)
  expect(setWorkingDir).toHaveBeenLastCalledWith('draft', '/w/api')
})

it('waits for a pane when a project is added elsewhere', async () => {
  requestProjectChat({ folder: '/w/web' })
  await mount()
  expect(createNew).toHaveBeenCalledTimes(1)
  expect(setWorkingDir).toHaveBeenCalledWith('draft', '/w/web')
})

it('leaves the folder of a project that is still being cloned alone', async () => {
  await mount()
  await act(async () =>
    seedChatProjectsForTests(
      [
        {
          id: 'web',
          name: 'web',
          color: 'blue',
          folders: ['/w/web'],
          created_at_ms: 1,
          updated_at_ms: 1,
          clone: {
            id: 'c1',
            url: '',
            path: '/w/web',
            state: 'running',
            revision: 1,
            heard_at: 1,
            started_at: 1,
          },
        },
      ],
      2,
    ),
  )
  await click('[data-by-name]')
  expect(setWorkingDir).toHaveBeenCalledWith('draft', '/w/web')
  expect(mocks.validateWorkspaceDir).not.toHaveBeenCalled()
})

it.each([
  ["takes the project's next folder", '[data-plus]', '/w/web-docs'],
  [
    'stays in a folder chosen by name, and says so,',
    '[data-by-name]',
    '/w/web',
  ],
])('%s when it is gone', async (_what, button, ends) => {
  await mount()
  await act(async () =>
    seedChatProjectsForTests(
      [
        {
          id: 'web',
          name: 'web',
          color: 'blue',
          folders: ['/w/web', '/w/web-docs'],
          created_at_ms: 1,
          updated_at_ms: 1,
        },
      ],
      2,
    ),
  )
  let looked = (_result: object) => {}
  mocks.validateWorkspaceDir
    .mockReturnValueOnce(new Promise((done) => (looked = done)))
    .mockResolvedValue({ ok: true, path: '/w/web-docs' })
  await click(button)
  const ctx = mocks.useConversationsCtx()
  mocks.useConversationsCtx.mockReturnValue({
    ...ctx,
    conversations: [{ ...ctx.conversations[0], workingDir: '/w/web' }],
  })
  await rerender()
  await act(async () => looked({ ok: false, error: 'gone', code: 'S211' }))
  expect(setWorkingDir).toHaveBeenLastCalledWith('draft', ends)
  // For the next folder that is in AskProject.waiting: no chat moves here.
  if (button === '[data-by-name]')
    expect(document.body.textContent).toContain('The folder of “web” is gone.')
})

it('takes the chat out of the project it was put in by name', async () => {
  const moveToProject = vi.fn(async () => {})
  await mount(true, { moveToProject })
  const ctx = mocks.useConversationsCtx()
  mocks.useConversationsCtx.mockReturnValue({
    ...ctx,
    // Picked before, through a link that leads out of "api".
    conversations: [
      { ...ctx.conversations[0], workingDir: '/elsewhere', projectId: 'api' },
    ],
  })
  await rerender()
  await click('[data-plus]')
  expect(moveToProject).toHaveBeenCalledWith('draft', 'web')
})

it('asks before the quick dialog, which then has the project', async () => {
  saveNewChatMode('dialog')
  await mount()
  await click('[data-new]')
  expect(list()).not.toBeNull()
  expect(document.querySelector('textarea')).toBeNull()
  await act(async () =>
    [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find((row) => row.textContent?.includes('api'))
      ?.click(),
  )
  expect(document.querySelector('textarea')).not.toBeNull()
  expect(
    document.querySelector('[aria-label="select folder, current folder: api"]'),
  ).not.toBeNull()
  expect(createNew).not.toHaveBeenCalled()
})

it('asks nothing where no chat has a folder', async () => {
  await mount(false)
  await click('[data-new]')
  expect(createNew).toHaveBeenCalled()
  expect(list()).toBeNull()
})

it('leaves an open quick dialog alone when New chat comes again', async () => {
  saveNewChatMode('dialog')
  seedChatProjectsForTests([])
  await mount()
  await click('[data-new]')
  const message = document.querySelector('textarea') as HTMLTextAreaElement
  const setter = Object.getOwnPropertyDescriptor(
    HTMLTextAreaElement.prototype,
    'value',
  )?.set
  await act(async () => {
    setter?.call(message, 'half a thought')
    message.dispatchEvent(new Event('input', { bubbles: true }))
  })
  // With projects by now, the list would come over it.
  await act(async () => seedTwo(2))
  await act(async () => requestChatDialog('new-chat'))
  expect(list()).toBeNull()
  expect(document.querySelector('textarea')?.value).toBe('half a thought')
})

it('puts what was pasted for a chat that is gone into a new one', async () => {
  await mount()
  await click('[data-new]')
  const paste = new Event('paste', { bubbles: true, cancelable: true })
  Object.assign(paste, {
    clipboardData: { getData: () => 'a stack trace', files: [] },
  })
  await act(async () => list()?.dispatchEvent(paste))
  mocks.useConversationsCtx.mockReturnValue({
    ...mocks.useConversationsCtx(),
    conversations: [],
    active: null,
    activeId: null,
  })
  await rerender()
  createNew.mockClear()
  await act(async () =>
    list()?.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
    ),
  )
  await act(async () => {})
  expect(createNew).toHaveBeenCalledWith({
    text: 'a stack trace',
    title: undefined,
    noProject: false,
  })
})

it('starts the chat of the quick dialog without a project when that was picked', async () => {
  saveNewChatMode('dialog')
  await mount()
  await click('[data-new]')
  await act(async () =>
    [...document.querySelectorAll<HTMLElement>('[role="option"]')]
      .find((row) => row.textContent?.includes('No project'))
      ?.click(),
  )
  await click('[aria-label="Open as a full chat"]')
  // Said while the chat is made: a moment later nobody finds it yet.
  expect(createNew).toHaveBeenCalledWith(
    expect.objectContaining({ noProject: true }),
  )
})

const readers = new Set<() => void>()
const chats = {
  now: {} as { conversations: Conversation[] },
  subscribe: (reader: () => void) => {
    readers.add(reader)
    return () => readers.delete(reader)
  },
  set: (next: object) => {
    chats.now = { ...chats.now, ...next }
    for (const reader of [...readers]) reader()
  },
}

/** A chat with messages, in front of the unsent one. */
const openChat = async (extra: object, others: object = {}) => {
  await mount(true, others)
  const ctx = mocks.useConversationsCtx()
  const sent = {
    ...ctx.conversations[0],
    id: 'sent',
    draft: false,
    messages: [{ id: 'm', role: 'user', parts: [] }],
    ...extra,
  }
  // Drawn anew on a store: what changes in it is on the page at once, as with
  // the real provider.
  await act(async () => root.unmount())
  chats.now = {
    ...ctx,
    conversations: [sent, ...ctx.conversations],
    activeId: 'sent',
    active: sent,
  }
  mocks.useConversationsCtx.mockImplementation(() =>
    useSyncExternalStore(chats.subscribe, () => chats.now),
  )
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await rerender()
}

/** New chat puts the unsent chat in front, as the real one does. */
const newChatShows = (unsent: object) => {
  const [sent, before] = chats.now.conversations
  const draft = { ...before, ...unsent }
  createNew.mockImplementationOnce(() => {
    chats.set({
      conversations: [sent, draft],
      activeId: 'draft',
      active: draft,
    })
    return 'draft'
  })
}

it('starts one in the project of the chat that is open, without asking', async () => {
  await openChat({ workingDir: '/w/api' })
  await act(async () => requestChatDialog('new-chat-here'))
  expect(setWorkingDir).toHaveBeenCalledWith('draft', '/w/api')
  expect(list()).toBeNull()
})

it('asks when that chat is in no project', async () => {
  await openChat({ workingDir: '/w/notes', projectId: 'none' })
  newChatShows({})
  await act(async () => requestChatDialog('new-chat-here'))
  expect(setWorkingDir).not.toHaveBeenCalled()
  expect(list()).not.toBeNull()
})

it('starts one without a project, and takes the unsent chat out of its own', async () => {
  const chooseNoProject = vi.fn()
  const moveToProject = vi.fn(async () => {})
  await mount(true, { chooseNoProject, moveToProject })
  const ctx = mocks.useConversationsCtx()
  mocks.useConversationsCtx.mockReturnValue({
    ...ctx,
    conversations: [
      { ...ctx.conversations[0], workingDir: '/w/api', projectId: 'api' },
    ],
  })
  await rerender()
  await act(async () => requestChatDialog('new-chat-without-project'))
  expect(chooseNoProject).toHaveBeenCalledWith('draft')
  expect(moveToProject).toHaveBeenCalledWith('draft', 'none')
  expect(list()).toBeNull()
  // As when it is picked from the list: the next list marks it.
  expect(loadNewChatNoProject()).toBe(true)
})

// Prevents: the key taking a chat with something written in it out of its project.
it('starts another one beside a chat that is written, and leaves that as it is', async () => {
  const chooseNoProject = vi.fn()
  await mount(true, { chooseNoProject, getDraftText: () => 'half a thought' })
  await act(async () => requestChatDialog('new-chat-without-project'))
  expect(createNew).toHaveBeenCalledWith({ text: '', noProject: true })
  expect(chooseNoProject).not.toHaveBeenCalled()
})

it('makes one without a project when no unsent chat is there', async () => {
  const chooseNoProject = vi.fn()
  await mount(true, { chooseNoProject, conversations: [], active: null })
  await act(async () => requestChatDialog('new-chat-without-project'))
  expect(createNew).toHaveBeenCalledWith({ text: '', noProject: true })
  expect(chooseNoProject).not.toHaveBeenCalled()
})

it.each([
  ['new-chat-here', 'api'],
  ['new-chat-without-project', 'No project'],
] as const)(
  'opens the quick dialog with the place for %s',
  async (dialog, name) => {
    saveNewChatMode('dialog')
    await openChat({ workingDir: '/w/api' })
    await act(async () => requestChatDialog(dialog))
    expect(list()).toBeNull()
    expect(createNew).not.toHaveBeenCalled()
    expect(document.querySelector('[role="dialog"]')?.textContent).toContain(
      name,
    )
  },
)

/** As typed on this machine: the user agent decides which chord counts. */
const pressChord = (key: string) =>
  act(async () => {
    const mac = shortcutPlatform() === 'mac'
    const at = document.activeElement ?? document.body
    at.dispatchEvent(
      new KeyboardEvent('keydown', {
        key,
        code: `Key${key}`,
        bubbles: true,
        cancelable: true,
        ...(mac
          ? { ctrlKey: true, metaKey: key === 'G', shiftKey: key === 'N' }
          : { altKey: true, shiftKey: true }),
      }),
    )
  })

it('starts one from the keys over the open question, which is not answered', async () => {
  const chooseNoProject = vi.fn()
  await mount(true, { chooseNoProject })
  await click('[data-new]')
  expect(list()).not.toBeNull()
  await pressChord('N')
  expect(document.querySelector('[role="dialog"]')).toBeNull()
  expect(chooseNoProject).toHaveBeenCalledWith('draft')
  expect(setWorkingDir).not.toHaveBeenCalled()
})

it.each([
  ['filled in', { workingDir: '/w/web', workingDirPrefilled: true }],
  ['chosen before', { workingDir: '/w/web', projectId: 'web' }],
])(
  'means the chat the person came from while the question is up, with a place %s',
  async (_name, unsent) => {
    await openChat({ workingDir: '/w/api' })
    newChatShows(unsent)
    await click('[data-new]')
    await rerender()
    expect(list()).not.toBeNull()
    await pressChord('G')
    expect(list()).toBeNull()
    expect(setWorkingDir).toHaveBeenLastCalledWith('draft', '/w/api')
  },
)

it('means the chat that is shown once the question is gone', async () => {
  await openChat({ workingDir: '/w/api' })
  newChatShows({ workingDir: '/w/web', workingDirPrefilled: true })
  await click('[data-new]')
  await rerender()
  await act(async () => leaveNewChatPage())
  await pressChord('G')
  expect(setWorkingDir).toHaveBeenLastCalledWith('draft', '/w/web')
})

it('does nothing on the keys behind another dialog', async () => {
  const chooseNoProject = vi.fn()
  await mount(true, { chooseNoProject })
  const over = document.body.appendChild(document.createElement('div'))
  over.setAttribute('role', 'dialog')
  const field = over.appendChild(document.createElement('input'))
  field.focus()
  await pressChord('N')
  expect(chooseNoProject).not.toHaveBeenCalled()
  expect(document.activeElement).toBe(field)
})
