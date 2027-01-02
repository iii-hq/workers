import { act, useState } from 'react'
import type { Root } from 'react-dom/client'
import { vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { NO_PINNING } from '@/hooks/use-chat-pinning'
import { NO_SNOOZING } from '@/hooks/use-chat-placement'
import type { Conversation } from '@/types/chat'
import { useGroupActions } from '../../chat/use-group-actions'
import { useSettleActions } from '../../chat/use-settle-actions'
import { ConversationSidebar } from '../ConversationSidebar'
import { engine, grouping } from './list-test-kit'

/** A list that hears the engine's answer to each change, including Undo. */
export const calls: [string, boolean][] = []
export const pin = vi.fn(async () => ({}))

export function renderGroupList(
  root: Root,
  initial: Conversation[],
  {
    available = true,
    pins = [],
    openId = null,
  }: { available?: boolean; pins?: string[]; openId?: string | null } = {},
) {
  const pinning = {
    ...NO_PINNING,
    available: true,
    ids: pins,
    now: () => pins,
    set: pin,
  }
  engine.shown = initial
  function List() {
    const [conversations, show] = useState(initial)
    engine.show = (next) => {
      engine.shown = next
      show(next)
    }
    const groups = useGroupActions(grouping, conversations)
    const settle = useSettleActions({
      settling: {
        available,
        now: (id) => engine.shown.find((c) => c.id === id)?.settled,
        set: async (id, to) => {
          calls.push([id, to])
          if (id === 'refused') return { error: new Error('offline') }
          engine.show(
            engine.shown.map((c) =>
              c.id === id ? { ...c, settled: to ? { at: 5 } : undefined } : c,
            ),
          )
          return {}
        },
      },
      snoozing: NO_SNOOZING,
      pinning,
      conversations,
      listOrder: () => conversations.map((c) => c.id),
      goOn: vi.fn(),
    })
    return (
      <ConversationSidebar
        conversations={conversations}
        groups={groups}
        settle={settle}
        pinning={pinning}
        activeId={openId}
        onSelect={vi.fn()}
        onRename={vi.fn()}
        onRemove={vi.fn()}
      />
    )
  }
  act(() =>
    root.render(
      <TooltipProvider>
        <List />
      </TooltipProvider>,
    ),
  )
}
