import { SideChatToast } from '@/components/chat/side-chats'
import { dismissTitleNotice, useTitleNotice } from '@/lib/title-regeneration'

/** How "Regenerate title" went, when the title itself doesn't show it. */
export function TitleNotice() {
  return (
    <SideChatToast toast={useTitleNotice()} onDismiss={dismissTitleNotice} />
  )
}
