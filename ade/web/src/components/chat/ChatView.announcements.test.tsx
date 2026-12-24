// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({ call: vi.fn().mockResolvedValue(null) }),
}))
vi.mock('./Composer', () => ({ Composer: () => <textarea /> }))
vi.mock('./MessageList', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  MessageList: () => null,
}))

import { ChatView } from './ChatView'

const chat: Conversation = {
  id: 'chat-1',
  title: 'Ship the parser',
  model: null,
  status: 'done',
  serverStatusUpdatedAt: 1,
  hydrated: true,
  started: true,
  messages: [{ id: 'm1', role: 'user', content: 'Go', createdAt: 1 }],
  createdAt: 1,
  updatedAt: 1,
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
  localStorage.clear()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})

afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

/** Everything the page's live regions hold after the chat looks like this. */
async function spoken(fields: Partial<Conversation>) {
  const noop = vi.fn()
  await act(async () => {
    root.render(
      <TooltipProvider>
        <ChatView
          conversation={{ ...chat, ...fields }}
          backend={{ id: 'real', stream: vi.fn() } as unknown as ChatBackend}
          modelOptions={[]}
          onUpdateModel={noop}
          onUpdateThinkingLevel={noop}
          onUpdateWorkingDir={noop}
          onAppendMessage={noop}
          onPatchMessage={noop}
          onCompactConversation={noop}
        />
      </TooltipProvider>,
    )
  })
  const live =
    '[role="status"]:not([aria-live="off"]), [role="alert"], [aria-live="polite"], [aria-live="assertive"]'
  return [...host.querySelectorAll(live)]
    .map((region) => region.textContent)
    .filter(Boolean)
}

it.each([
  ['stopped', { status: 'done', statusReason: 'stopped' }, ['Stopped']],
  [
    'failed',
    { status: 'error', statusReason: 'no credit' },
    ['Working', 'response failed: no credit'],
  ],
] as const)(
  'says once that a turn %s, whichever tab started it',
  async (_name, end, heard) => {
    expect(await spoken({})).toEqual([])
    expect(
      await spoken({ status: 'working', serverStatusUpdatedAt: 2 }),
    ).toEqual(['Working'])
    const now = await spoken({ ...end, serverStatusUpdatedAt: 3 })
    expect([...now].sort()).toEqual([...heard].sort())
  },
)
