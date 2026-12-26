import { type ComponentProps, use } from 'react'
import { ConversationDetailsDialog } from '@/components/chat/ConversationDetailsDialog'
import { ListedConversations } from './listed-conversations'

/** A row's details. Reads the whole list only while it is in use
 *  (`ListedConversations`). */
export function RowDetailsDialog(
  props: ComponentProps<typeof ConversationDetailsDialog>,
) {
  return (
    <ConversationDetailsDialog
      {...props}
      conversations={use(ListedConversations)}
    />
  )
}
