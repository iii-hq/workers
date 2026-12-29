import { useEffect, useRef } from 'react'
import { isChildSession } from '@/lib/archive-calls'
import type { SettleView } from '@/lib/chat-settled'
import type { Conversation } from '@/types/chat'
import type { PageCommandsApi } from '@/types/injectable-ui'
import type { SettleActions } from './use-settle-actions'

const KEYWORDS = ['settle', 'done', 'finished', 'reopen']
const BACK = [
  {
    state: 'settled',
    id: 'reopen',
    title: 'Reopen chat',
    detail: 'Take this chat out of Settled',
  },
  {
    state: 'soon',
    id: 'keep-open',
    title: 'Keep chat open',
    detail: 'Don’t settle it when it’s done',
  },
] as const

/** The open chat in the palette: "Settle chat", or "Reopen chat". */
export function useSettleCommands({
  commands,
  settle,
  chat,
  view,
}: {
  commands: PageCommandsApi | undefined
  settle: SettleActions
  chat: Pick<
    Conversation,
    'id' | 'draft' | 'parentId' | 'sessionMetadata'
  > | null
  view: SettleView
}) {
  const latest = useRef({ settle, chat, view })
  useEffect(() => {
    latest.current = { settle, chat, view }
  })
  const { available } = settle
  useEffect(() => {
    if (!available || !commands) return
    const main = () => {
      const { chat } = latest.current
      return chat && !chat.draft && !isChildSession(chat) ? chat : null
    }
    return commands.register([
      {
        id: 'settle',
        title: 'Settle chat',
        detail: 'Done: put it under Settled',
        keywords: KEYWORDS,
        enabled: () => main() !== null && latest.current.view.state === 'open',
        run: () => {
          const chat = main()
          if (chat) latest.current.settle.settle([chat.id])
        },
      },
      ...BACK.map(({ state, ...command }) => ({
        ...command,
        keywords: KEYWORDS,
        enabled: () => main() !== null && latest.current.view.state === state,
        run: () => {
          const chat = main()
          if (chat) latest.current.settle.reopen([chat.id])
        },
      })),
    ])
  }, [available, commands])
}
