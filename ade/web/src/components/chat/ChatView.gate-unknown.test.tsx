// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'

const gate = vi.hoisted(() => ({
  approvalGateAvailable: false,
  approvalGateUnknown: false,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call: async () => null,
    on: () => () => {},
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  }),
}))
vi.mock('@/lib/conversations-context', async (original) => ({
  ...(await original<object>()),
  useConversationsCtxOptional: () => ({
    conversations: [],
    connectionState: 'connected',
    harnessStatus: {
      present: true,
      loading: false,
      installing: false,
      error: null,
    },
    getDraftText: () => undefined,
    setDraftText: () => {},
    getDraftAttachments: () => undefined,
    setDraftAttachments: () => {},
    shellAvailable: false,
    worktreeAvailable: false,
    setSessionMetadata: () => {},
    ...gate,
  }),
}))
vi.mock('./ChatAside', async (original) => ({
  ...(await original<object>()),
  ChatAside: () => null,
}))
vi.mock('./MessageList', async (original) => ({
  ...(await original<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 's_1',
  title: 'New chat',
  model: null,
  hydrated: true,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  draft: true,
}

let root: Root
let host: HTMLDivElement
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: query.includes('min-width'),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

async function mode(now: Partial<typeof gate>) {
  Object.assign(gate, now)
  const nothing = vi.fn()
  await act(async () =>
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{ ...chat }}
          backend={{ id: 'real' } as ChatBackend}
          modelOptions={[]}
          catalogLoading={false}
          onUpdateModel={nothing}
          onUpdateThinkingLevel={nothing}
          onUpdateWorkingDir={nothing}
          onAppendMessage={nothing}
          onPatchMessage={nothing}
          onCompactConversation={nothing}
        />
      </TooltipProvider>,
    ),
  )
  return host.querySelector<HTMLButtonElement>('[aria-label="approval mode"]')
}

// Prevents: a message box without a word about permissions while the engine is
// too busy to say whether there is a gate.
it('says that it is checking while nobody knows whether there is a gate', async () => {
  const shown = await mode({ approvalGateUnknown: true })
  expect(shown?.textContent).toContain('Checking…')
  expect(shown?.disabled).toBe(true)
  // It was there, and nobody can say whether it still is.
  expect((await mode({ approvalGateAvailable: true }))?.textContent).toContain(
    'Checking…',
  )
})

it('has no mode on an engine without a gate', async () => {
  const none = { approvalGateAvailable: false, approvalGateUnknown: false }
  expect(await mode(none)).toBeNull()
})
