import { useEffect } from 'react'
import { useMediaQuery } from '@/hooks/use-media-query'
import { useConversationsCtx } from '@/lib/conversations-context'
import {
  CHAT_SCREEN,
  sessionIdForChatScreen,
  type TabScreen,
} from '@/lib/workspace-tabs'

const APP_NAME = 'iii ADE'

/**
 * Names the chat on screen in the browser's tab and the list of windows. Its
 * name comes first, since a tab shows only the start. The app alone where there
 * is no chat, or none that has a name yet.
 */
export function WindowTitle({
  screens,
  shown,
  sessionId,
}: {
  screens: readonly (TabScreen | null)[]
  /** A phone shows one of them at a time: this one. */
  shown: number
  /** A dedicated window keeps its own chat in the title, including beside pages. */
  sessionId?: string
}) {
  // As WorkspacePanes does it.
  const single = useMediaQuery('(width < 40rem)')
  const last = Math.max(0, screens.length - 1)
  const onScreen = single ? [screens[Math.min(shown, last)] ?? null] : screens
  // Installed as an app, the browser puts the app's name before the title.
  const installed = useMediaQuery('(display-mode: standalone)')
  const { activeId, conversations, conversationRecords } = useConversationsCtx()
  // Beside the chat the list follows, others can stand in panes of their own.
  const chatId =
    sessionId ??
    (onScreen.includes(CHAT_SCREEN)
      ? activeId
      : onScreen
          .map((screen) => screen && sessionIdForChatScreen(screen))
          .find(Boolean))
  const chat = (conversationRecords ?? conversations).find(
    (row) => row.id === chatId,
  )
  // A session without a title goes by its id in the list; nobody reads that.
  const name =
    chat && !chat.draft && chat.title !== chat.id ? chat.title.trim() : ''
  const title = !name ? APP_NAME : installed ? name : `${name} - ${APP_NAME}`
  useEffect(() => {
    document.title = title
  }, [title])
  return null
}
