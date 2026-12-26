import { renderToStaticMarkup } from 'react-dom/server'
import { beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { ChatBackend } from '@/lib/backend'
import type { Conversation } from '@/types/chat'

const { calls, list } = vi.hoisted(() => ({
  calls: [] as string[],
  list: {} as {
    onAlwaysAllow?: (
      sessionId: string,
      functionCallId: string,
      functionId: string,
      namespace?: string,
      pendingAt?: number,
    ) => Promise<void>
  },
}))
vi.mock('./MessageList', async (o) => ({
  ...(await o<object>()),
  MessageList: (props: typeof list) => {
    list.onAlwaysAllow = props.onAlwaysAllow
    return null
  },
}))
vi.mock('@/lib/backend/approval-settings', async (o) => ({
  ...(await o<object>()),
  approveAlways: async (_: string, functionId: string) => {
    calls.push(`rule ${functionId}`)
    return { mode: 'manual', always_allow: [], approved_always: [] }
  },
}))

import { ChatView } from './ChatView'

const conversation: Conversation = {
  id: 's',
  title: 'Chat',
  model: null,
  hydrated: true,
  started: true,
  messages: [{ id: 'm', role: 'user', content: 'hi', createdAt: 2 }],
  createdAt: 1,
  updatedAt: 1,
}

/** "Always allow" on a held `shell::exec`, on a gate that answers `resolve`. */
function alwaysAllow(resolve: () => Promise<void>) {
  const noop = vi.fn()
  const backend = {
    id: 'real',
    resolveApproval: (_: string, __: string, decision: string) => {
      calls.push(decision)
      return resolve()
    },
  } as unknown as ChatBackend
  renderToStaticMarkup(
    <TooltipProvider>
      <ChatView
        conversation={conversation}
        backend={backend}
        modelOptions={[]}
        catalogLoading={false}
        onUpdateModel={noop}
        onUpdateThinkingLevel={noop}
        onUpdateWorkingDir={noop}
        onAppendMessage={noop}
        onPatchMessage={noop}
        onCompactConversation={noop}
      />
    </TooltipProvider>,
  )
  if (!list.onAlwaysAllow) throw new Error('no Always allow')
  return list.onAlwaysAllow('s', 'c1', 'shell::exec', undefined, 1_700)
}

beforeEach(() => {
  calls.length = 0
})

it('saves the rule once the decision counted', async () => {
  await alwaysAllow(async () => {})
  expect(calls).toEqual(['allow', 'rule shell::exec'])
})

it('saves no rule when nothing was decided', async () => {
  const refused = alwaysAllow(async () => {
    throw new Error('Nothing was decided')
  })
  await expect(refused).rejects.toThrow('Nothing was decided')
  expect(calls).toEqual(['allow'])
})
