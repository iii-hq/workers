import uiClasses from '@iii-dev/console-ui/ui-classes'
import { UnsentChatRow } from '@/components/sidebar/UnsentChatRow'
import { useUnsentRows } from '@/hooks/use-unsent-rows'
import { cn } from '@/lib/utils'
import type { ListProps } from './ChatListPart'

/**
 * The chats that were written and never sent, above a list a worker draws. It
 * isn't handed them, and what a person wrote is never lost with a choice of
 * list.
 */
export function UnsentChats({
  conversations,
  activeId,
  narrow = false,
  chatProjects,
  onSelect,
  onDiscardDraft,
}: ListProps) {
  const unsent = useUnsentRows(conversations, activeId)
  if (unsent.length === 0) return null
  return (
    <div
      className={cn(
        uiClasses.tree,
        'conversation-tree max-h-1/3 shrink-0 overflow-y-auto px-2 pb-1',
      )}
      data-narrow={narrow || undefined}
    >
      {unsent.map((draft) => {
        const { id } = draft.conversation
        return (
          <UnsentChatRow
            key={id}
            {...draft}
            active={id === activeId}
            projects={chatProjects}
            onSelect={() => onSelect(id)}
            onDiscard={
              onDiscardDraft && ((keyboard) => onDiscardDraft(id, keyboard))
            }
          />
        )
      })}
    </div>
  )
}
