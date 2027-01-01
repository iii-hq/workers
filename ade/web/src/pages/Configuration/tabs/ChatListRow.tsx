import { PartRow } from '@/components/parts/PartRow'
import { chatLists } from '@/lib/chat-parts'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/** Which list the chats stand in. Hidden while no worker offers one. */
export const ChatListRow = () => (
  <PartRow
    kind={chatLists}
    id={GENERAL_ANCHOR.chatList}
    label="Chat list"
    description="How your chats are listed, on every device."
  />
)
