// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import { NO_PROJECT } from '@/lib/backend/projects'
import type { Conversation } from '@/types/chat'

const ctx = vi.hoisted(() => ({
  conversations: [],
  connectionState: 'connected',
  backend: { id: 'real' },
  harnessStatus: { present: true },
  modelOptions: [{ id: 'provider::a' }],
  getDraftText: () => undefined,
  getDraftAttachments: () => undefined,
  shellAvailable: true,
  worktreeAvailable: false,
  approvalGateAvailable: false,
  setSessionMetadata: () => {},
  prefillWorkingDir: () => {},
  chooseNoProject: vi.fn(),
  moveToProject: vi.fn(async () => {}),
}))
vi.mock('@/lib/iii-client', () => ({
  // Never answers, so what a test puts in place stands.
  getIiiClient: () => new Promise(() => {}),
}))
vi.mock('@/lib/conversations-context', async (o) => ({
  ...(await o<object>()),
  useConversationsCtxOptional: () => ctx,
}))
vi.mock('./Composer', async (o) => ({
  ...(await o<object>()),
  Composer: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 'new',
  title: 'New chat',
  model: 'provider::a',
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  draft: true,
  workingDir: '/w/shop',
}

let root: Root
const show = (conversation: Conversation) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={{ id: 'real' } as ChatBackend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={vi.fn()}
          onUpdateThinkingLevel={vi.fn()}
          onUpdateWorkingDir={vi.fn()}
          onAppendMessage={vi.fn()}
          onPatchMessage={vi.fn()}
          onCompactConversation={vi.fn()}
        />
      </TooltipProvider>,
    ),
  )
const startWithout = () =>
  act(async () =>
    [...document.querySelectorAll('button')]
      .find((b) => b.textContent === 'or start without a project')
      ?.click(),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: true,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  ctx.chooseNoProject.mockClear()
  ctx.moveToProject.mockClear()
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('takes the chat out of the project it was put in by name', async () => {
  await show({ ...chat, projectId: 'shop' })
  await startWithout()
  expect(ctx.moveToProject).toHaveBeenCalledWith('new', NO_PROJECT)
  expect(ctx.chooseNoProject).toHaveBeenCalledWith('new')
})

it.each([undefined, NO_PROJECT])(
  'only leaves the folder when the chat is in no named project (%s)',
  async (projectId) => {
    await show({ ...chat, projectId })
    await startWithout()
    expect(ctx.moveToProject).not.toHaveBeenCalled()
    expect(ctx.chooseNoProject).toHaveBeenCalledWith('new')
  },
)
