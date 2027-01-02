import type { ComponentProps } from 'react'
import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'
import { ChatView } from './ChatView'

const spy = vi.hoisted(() => ({
  offered: vi.fn(),
  settings: {} as Record<string, unknown>,
}))
vi.mock('@/hooks/use-next-prompt', () => ({
  useNextPrompt: (_chat: unknown, offered: boolean) => {
    spy.offered(offered)
  },
}))
vi.mock('@/hooks/use-chat-settings', async (original) => ({
  ...(await original<object>()),
  useChatSettings: () => ({ settings: spy.settings }),
}))

const conversation: Conversation = {
  id: 's_chat',
  title: 'Fix the build',
  model: null,
  hydrated: true,
  status: 'done',
  messages: [
    { id: 'm1', role: 'user', content: 'Fix it', createdAt: 1 },
    { id: 'm2', role: 'assistant', content: 'Fixed.', createdAt: 2 },
  ],
  createdAt: 1,
  updatedAt: 2,
}

function offered(
  over: Partial<Conversation> = {},
  props: Partial<ComponentProps<typeof ChatView>> = {},
): boolean {
  const mutate = vi.fn()
  renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={{ ...conversation, ...over }}
        backend={{ id: 'mock' } as ChatBackend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={mutate}
        onUpdateThinkingLevel={mutate}
        onUpdateWorkingDir={mutate}
        onAppendMessage={mutate}
        onPatchMessage={mutate}
        onCompactConversation={mutate}
        {...props}
      />
    </TooltipProvider>,
  )
  return spy.offered.mock.lastCall?.[0]
}

beforeEach(() => {
  spy.offered.mockClear()
  spy.settings = { next_prompt: { enabled: true } }
})

it('offers a next prompt in a chat somebody looks at', () => {
  expect(offered()).toBe(true)
})

// Each of these would send the end of the chat to another model for nobody.
it.each<[string, Partial<Conversation>, object]>([
  ['behind another tab', {}, { visible: false }],
  ["in a sub-agent's chat", { parentId: 's_root' }, {}],
  ['in a read-only one', { sessionMetadata: { read_only: true } }, {}],
  ['in a new one', { draft: true, messages: [] }, {}],
  ['while a turn runs', { status: 'working' }, {}],
  ['while a question waits', { statusReason: 'awaiting answer' }, {}],
  ['after a turn that failed', { status: 'error' }, {}],
  ['after one that was stopped', { statusReason: 'stopped' }, {}],
])('offers none %s', (_, over, props) => {
  expect(offered(over, props)).toBe(false)
})

it('offers none when it is off, or the harness has none', () => {
  spy.settings = { next_prompt: { enabled: false } }
  expect(offered()).toBe(false)
  spy.settings = {}
  expect(offered()).toBe(false)
})
