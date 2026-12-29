import type { CommandPaletteProps } from '@/components/CommandPalette'
import {
  type NewChatQuestion,
  setNewChatPageSlot,
} from '@/lib/palette/new-chat-page'

export const NEW_CHAT_PAGE = 'New chat in…'

/** The palette's page for a pane's question; the pane draws the list in it. */
export const newChatPage = (
  question: NewChatQuestion,
): NonNullable<CommandPaletteProps['page']> => ({
  label: NEW_CHAT_PAGE,
  onEscape: question.dismiss,
  content: (
    <div ref={setNewChatPageSlot} className="flex min-h-0 flex-1 flex-col" />
  ),
})
