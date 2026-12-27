import { useEffect } from 'react'
import { useConversationsCtx } from '@/lib/conversations-context'
import {
  CHAT_SCREEN,
  sessionIdForChatScreen,
  type WorkspaceTab,
} from '@/lib/workspace-tabs'

const APP_NAME = 'iii ADE'

/**
 * Names the chat on screen in the browser's tab, its history and the list of
 * windows. Its name comes first, since a tab shows only the start. The app
 * alone where there is no chat, or none that has a name yet.
 */
export function WindowTitle({ tab }: { tab: Pick<WorkspaceTab, 'screens'> }) {
  const { activeId, conversations, conversationRecords } = useConversationsCtx()
  // Beside the chat the list follows, others can stand in panes of their own.
  const chatId = tab.screens.includes(CHAT_SCREEN)
    ? activeId
    : tab.screens
        .map((screen) => screen && sessionIdForChatScreen(screen))
        .find(Boolean)
  const chat = (conversationRecords ?? conversations).find(
    (row) => row.id === chatId,
  )
  // A session without a title goes by its id in the list; nobody reads that.
  const name =
    chat && !chat.draft && chat.title !== chat.id ? chat.title.trim() : ''
  const title = name ? `${name} - ${APP_NAME}` : APP_NAME
  useEffect(() => {
    document.title = title
  }, [title])
  return null
}
