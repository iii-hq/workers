// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({ useConversationsCtx: vi.fn() }))

vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: mocks.useConversationsCtx,
  useConversationsCtxOptional: () => null,
}))
vi.mock('@/hooks/use-container-narrow', () => ({
  useContainerNarrow: () => [() => {}, false],
}))
vi.mock('@/hooks/use-media-query', () => ({
  DESKTOP_POINTER_QUERY: '(hover: hover) and (pointer: fine)',
  useMediaQuery: () => false,
}))
vi.mock('@/components/sidebar/ConversationSidebar', () => ({
  ConversationSidebar: ({
    onCreate,
    onCreateInProject,
  }: {
    onCreate: () => void
    onCreateInProject: (path: string) => void
  }) => (
    <>
      <button type="button" data-new onClick={onCreate} />
      <button
        type="button"
        data-plus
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
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => {
    throw new Error('no engine in tests')
  },
}))

import { TooltipProvider } from '@/components/shadcn/tooltip'
import { seedChatProjectsForTests } from '@/hooks/use-chat-projects'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { requestChatDialog } from '@/lib/chat-requests'
import { saveNewChatMode } from '@/lib/new-chat-mode'
import { loadNewChatNoProject, saveNewChatNoProject } from '@/lib/storage'
import { ChatPanel } from './ChatPanel'

let root: Root
const createNew = vi.fn(() => 'draft')
const setWorkingDir = vi.fn()

async function mount(shellAvailable = true) {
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
    moveToProject: vi.fn(),
    backend: { id: 'real' },
    modelOptions: [],
    catalogLoading: false,
    connectionState: 'connected',
    missingConversationIds: new Set(),
    shellAvailable,
  })
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <QueryClientProvider client={new QueryClient()}>
        <TooltipProvider>
          <ChatPanel />
        </TooltipProvider>
      </QueryClientProvider>,
    ),
  )
}
const list = () => document.querySelector('input[role="combobox"]')
const click = (selector: string) =>
  act(async () => document.querySelector<HTMLElement>(selector)?.click())

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.clearAllMocks()
  localStorage.clear()
  setChatCapabilitiesForTests({ projects: true })
  seedChatProjectsForTests(
    ['web', 'api'].map((id) => ({
      id,
      name: id,
      color: 'blue' as const,
      folders: [`/w/${id}`],
      created_at_ms: 1,
      updated_at_ms: 1,
    })),
  )
})
afterEach(async () => {
  await act(async () => root.unmount())
  seedChatProjectsForTests(null)
  setChatCapabilitiesForTests(null)
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('asks from the button and from the shortcut', async () => {
  await mount()
  await click('[data-new]')
  expect(createNew).toHaveBeenCalledTimes(1)
  expect(list()).not.toBeNull()
  await act(async () => requestChatDialog('new-chat'))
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
