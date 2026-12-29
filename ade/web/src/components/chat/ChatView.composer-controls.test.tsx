// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'

/* Hoisted so every other `composerControls` memo dependency stays equal
   across two renders: the profile switch test then passes only when
   `conversation.agentProfile` is a dependency. */
const mocks = vi.hoisted(() => {
  const probe = {
    id: 'profile-options',
    path: 'iii-directory/page.js',
    scope: 'iii-directory',
    render: () => null,
  }
  return {
    controls: [probe],
    ctx: {
      conversations: [],
      connectionState: 'connected',
      harnessStatus: { kind: 'ready' },
      getDraftText: () => undefined,
      getDraftAttachments: () => undefined,
      shellAvailable: true,
      worktreeAvailable: false,
      approvalGateAvailable: false,
      setSessionMetadata: () => {},
    },
  }
})
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: async () => null }),
}))
vi.mock('@/lib/ui-slots', async (o) => ({
  ...(await o<object>()),
  useExtComposerControls: () => mocks.controls,
}))
vi.mock('@/lib/conversations-context', async (o) => ({
  ...(await o<object>()),
  useConversationsCtxOptional: () => mocks.ctx,
}))
vi.mock('./composer/worker-controls', async (o) => {
  const actual = await o<typeof import('./composer/worker-controls')>()
  return {
    ...actual,
    composerControlNodes: vi.fn(actual.composerControlNodes),
  }
})

import { ChatView } from './ChatView'
import { composerControlNodes } from './composer/worker-controls'

const draft: Conversation = {
  id: 'new',
  title: 'New chat',
  model: null,
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  draft: true,
}
const last = () => vi.mocked(composerControlNodes).mock.calls.at(-1)?.[1]

let root: Root
let host: HTMLDivElement

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  vi.mocked(composerControlNodes).mockClear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

async function mount(conversation: Conversation) {
  const mutate = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={conversation}
          backend={{ id: 'real' } as ChatBackend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={mutate}
          onUpdateThinkingLevel={mutate}
          onUpdateWorkingDir={mutate}
          onAppendMessage={mutate}
          onPatchMessage={mutate}
          onCompactConversation={mutate}
        />
      </TooltipProvider>,
    )
  })
}

it("passes a draft's agent profile, which its metadata does not hold yet", async () => {
  await mount({
    ...draft,
    agentProfile: {
      id: 'workflow',
      name: 'Workflow',
      icon: 'code',
      color: 'green',
    },
  })
  expect(last()?.agentProfile).toEqual({
    id: 'workflow',
    name: 'Workflow',
    icon: 'code',
    color: 'green',
  })
  expect(last()?.metadata).toEqual({})
})

it('passes none when the chat has no agent profile', async () => {
  await mount(draft)
  expect(last()).toBeDefined()
  expect(last()?.agentProfile).toBeUndefined()
})

it('follows a profile switch on the same draft', async () => {
  await mount({ ...draft, agentProfile: { id: 'workflow', name: 'Workflow' } })
  // The same root: a re-render, not a remount.
  await mount({ ...draft, agentProfile: { id: 'deepwork', name: 'Deepwork' } })
  expect(last()?.agentProfile?.id).toBe('deepwork')
})
