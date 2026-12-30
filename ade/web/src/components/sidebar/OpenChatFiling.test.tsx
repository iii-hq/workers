// @vitest-environment jsdom
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, vi } from 'vitest'
import type { ArchivedConversations } from '@/hooks/use-archived-conversations'
import { type ChatPinning, NO_PINNING } from '@/hooks/use-chat-pinning'
import { loadPinnedConversationIds } from '@/lib/pinned-conversations'
import type { Conversation } from '@/types/chat'
import type { PageCommand } from '@/types/injectable-ui'
import { OpenChatFiling } from './OpenChatFiling'

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  localStorage.clear()
})

const chat: Conversation = {
  id: 'open',
  title: 'open',
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
}
const archive: ArchivedConversations = {
  available: true,
  chats: [],
  below: [],
  hasMore: false,
  loading: false,
  failed: false,
  load: () => {},
  set: async () => null,
  bringBack: async () => [],
}

/** Presses Pin for the open chat while its list is out of sight. */
async function pressPin(pinning: ChatPinning) {
  let offered: readonly PageCommand[] = []
  const commands = {
    register: (list: readonly PageCommand[]) => {
      offered = list
      return () => {}
    },
  }
  const root = createRoot(document.createElement('div'))
  await act(async () =>
    root.render(
      <OpenChatFiling
        commands={commands}
        openId="open"
        conversations={[chat]}
        archive={archive}
        pinning={pinning}
        order={() => ['open']}
        onArchiving={() => {}}
      />,
    ),
  )
  await act(async () => void offered.find(({ id }) => id === 'pin')?.run())
  await act(async () => root.unmount())
}

it('pins where the pins are kept: in the engine, or in this browser without one', async () => {
  const set = vi.fn<ChatPinning['set']>(async () => ({}))
  await pressPin({ ...NO_PINNING, available: true, set })
  expect(set).toHaveBeenCalledOnce()
  expect(set.mock.lastCall?.[0]).toBe('open')
  expect(loadPinnedConversationIds()).toEqual([])
  await pressPin(NO_PINNING)
  expect(set).toHaveBeenCalledOnce()
  expect(loadPinnedConversationIds()).toEqual(['open'])
})
