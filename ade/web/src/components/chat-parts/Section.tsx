import { CircleAlert } from '@iii-workers/icons'
import { createContext, useContext } from 'react'
import { ConversationGroupHeader } from '@/components/sidebar/ConversationGroupHeader'
import { useFold } from '@/lib/chat-list-folds'
import { ConsoleScope } from '@/lib/ui-scope'
import type { ChatListItem, ChatListSectionProps } from '@/types/injectable-ui'

export const SectionsContext = createContext<{
  list: string
  chats: readonly ChatListItem[]
  narrow: boolean
} | null>(null)

/** Chats under one of the ADE's own headings, which folds, for any list. */
export function Section({
  id,
  title,
  chatIds,
  startsFolded = false,
  children,
}: ChatListSectionProps) {
  const list = useContext(SectionsContext)
  if (!list) throw new Error('Section belongs inside a chat list')
  const [folded, toggle] = useFold(list.list, id, startsFolded)
  // A chat needs the person too when one of its sub-agents does.
  const inside = new Set(folded ? chatIds : [])
  const waiting = list.chats.filter(
    (chat) => chat.state === 'needs-you' && inside.has(chat.id),
  ).length
  const says = waiting === 1 ? '1 needs you' : `${waiting} need you`
  return (
    <section aria-label={title}>
      <h2 className="flex items-center">
        <ConsoleScope>
          <ConversationGroupHeader
            label={title}
            count={chatIds.length}
            collapsed={folded}
            onToggle={toggle}
            narrow={list.narrow}
          />
        </ConsoleScope>
        {waiting > 0 && (
          <span
            role="img"
            aria-label={says}
            title={says}
            className="mt-1.5 flex shrink-0 items-center pr-3 text-warn"
          >
            <CircleAlert aria-hidden className="size-4" />
          </span>
        )}
      </h2>
      {!folded && children}
    </section>
  )
}
