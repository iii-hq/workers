import { flushSync } from 'react-dom'
import { insideDialog } from '@/hooks/use-keybindings'
import { type ChatDialog, requestChatDialog } from '@/lib/chat-requests'

/**
 * The keys for a new chat that asks nothing. An open palette goes first and
 * gives the focus back before the chat asks for the caret. Behind Settings or
 * another dialog they do nothing: nobody would see the chat change its place.
 */
export function newChatKeys({
  closePalette,
  openChat,
  covered,
}: {
  closePalette: () => void
  openChat: () => void
  /** Something other than a dialog lies over the workspace. */
  covered: boolean
}) {
  const start = (dialog: ChatDialog) => () => {
    if (covered) return
    flushSync(closePalette)
    if (insideDialog(document.activeElement)) return
    openChat()
    requestChatDialog(dialog)
  }
  return {
    'chat.newLocal': start('new-chat-here'),
    'chat.newWithoutProject': start('new-chat-without-project'),
  }
}
