// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { ChatProject } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'

const mocks = vi.hoisted(() => ({ projects: [] as unknown[] }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/hooks/use-chat-projects', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  useChatProjects: () => ({
    available: true,
    loaded: true,
    projects: mocks.projects,
  }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => <div />,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 'c',
  title: 'Fix login bug',
  model: null,
  projectId: 'p1',
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}

let root: Root
let host: HTMLDivElement
const onCreateInProject = vi.fn()

async function open(conversation: Conversation) {
  const noop = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={{ id: 'mock', stream: vi.fn() } as unknown as ChatBackend}
          modelOptions={[]}
          panelTitle={conversation.title}
          onCreateInProject={onCreateInProject}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    ),
  )
}

const crumb = () => host.querySelector<HTMLElement>('[data-project-crumb]')
const chips = () => host.querySelector('[data-chat-header-details]')

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  mocks.projects = [
    {
      id: 'p1',
      name: 'workers',
      color: 'blue',
      folders: ['/w/main', '/w/site'],
    } as Partial<ChatProject>,
  ]
  onCreateInProject.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

// Prevents: a new chat in another of the project's folders than the one the
// person is working in.
it('starts a new chat in the project, in this chat’s folder of it', async () => {
  await open({ ...chat, workingDir: '/w/site/docs' })
  await act(async () => crumb()?.click())
  expect(onCreateInProject).toHaveBeenLastCalledWith('/w/site')
  await open({ ...chat, workingDir: '/elsewhere' })
  await act(async () => crumb()?.click())
  expect(onCreateInProject).toHaveBeenLastCalledWith('/w/main')
})

// Prevents: an empty row of chips under the header, or the folder lost with
// the project's chip.
it('keeps the folder under the header, and no row without one', async () => {
  await open({ ...chat, workingDir: '/w/main' })
  expect(chips()?.textContent).toContain('/w/main')
  expect(chips()?.textContent).not.toContain('workers')
  await open(chat)
  expect(chips()).toBeNull()
  expect(crumb()?.textContent).toBe('workers')
})
