import { type DragEvent, memo } from 'react'
import type { ChatProject } from '@/lib/backend/projects'
import type { ConversationDetailsDraft } from '@/lib/conversation-details'
import type { Conversation, ConversationKind } from '@/types/chat'
import { ConversationRow } from './ConversationRow'
import type { ReorderHandlers } from './ConversationSidebar'
import type { ConversationRowView } from './conversation-thread'
import { SwipeableRow } from './row-swipe/SwipeableRow'

/** What the list does for its rows: one object, whose functions stay the same. */
export type ConversationRowActions = {
  select: (id: string) => void
  rename: (id: string, title: string) => void
  remove: (id: string) => void
  saveDetails: (id: string, draft: ConversationDetailsDraft) => Promise<void>
  moveToProject: (id: string, projectId: string) => Promise<void>
  discardDraft: (id: string, keyboard: boolean) => void
  dropFiles: (id: string, files: File[]) => void
  toggleTree: (id: string) => void
  togglePin: (id: string) => void
  /** `to`: only if it isn't so already. */
  toggleArchive: (id: string, to?: boolean) => void
  snooze: (id: string, to: { until?: number }, keyboard: boolean) => void
  wake: (id: string, keyboard: boolean) => void
  askGroup: (id: string) => void
  leaveGroup: (id: string, keyboard: boolean) => void
  dragStart: (id: string, event: DragEvent) => void
  /** The handlers to rearrange a chat in its section, as it stands now. */
  reorder: (groupKey: string, id: string) => ReorderHandlers | undefined
}

interface ListedConversationRowProps {
  conversation: Conversation
  actions: ConversationRowActions
  /** What this list can do at all. */
  can: Readonly<
    Record<
      | 'saveDetails'
      | 'moveToProject'
      | 'discardDraft'
      | 'dropFiles'
      | 'snooze'
      | 'group'
      | 'dragToGroup',
      boolean
    >
  >
  view: ConversationRowView | undefined
  active: boolean
  depth: number
  hasChildren: boolean
  treeCollapsed: boolean
  caretColumn: boolean
  kind: ConversationKind | undefined
  projects: readonly ChatProject[] | undefined
  agentSwitch: boolean
  finishedUnseen: boolean
  failureSeen: boolean
  unsentText: string | undefined
  pinned: boolean
  canPin: boolean
  archived: boolean
  /** Why it can't be archived by itself, for a child that stands alone. */
  archivedWith: string | undefined
  asleep: boolean
  wakesAt: number | undefined
  woke: boolean
  /** Why it can't be snoozed. */
  snoozeHold: string | undefined
  /** It can go into groups and out of them. */
  groupable: boolean
  grouped: boolean
  /** The section it can be rearranged in. */
  reorderIn: string | undefined
  dragging: boolean
  canMoveUp: boolean
  canMoveDown: boolean
}

/**
 * One chat of the list. A streaming reply works the list out again with every
 * few words, and only the rows whose own data changed draw again: so nothing
 * here may be new without being different.
 */
export const ListedConversationRow = memo(function ListedConversationRow({
  conversation,
  actions,
  can,
  view,
  depth,
  canPin,
  asleep,
  snoozeHold,
  groupable,
  grouped,
  reorderIn,
  dragging,
  canMoveUp,
  canMoveDown,
  ...row
}: ListedConversationRowProps) {
  const { id } = conversation
  const reorder = () =>
    reorderIn === undefined ? undefined : actions.reorder(reorderIn, id)
  const drawn = (
    <ConversationRow
      {...row}
      conversation={conversation}
      view={view}
      depth={depth}
      onSelect={() => actions.select(id)}
      onRename={(title) => actions.rename(id, title)}
      onRemove={() => actions.remove(id)}
      onSaveDetails={
        can.saveDetails ? (draft) => actions.saveDetails(id, draft) : undefined
      }
      onMoveToProject={
        can.moveToProject
          ? (projectId) => actions.moveToProject(id, projectId)
          : undefined
      }
      onDiscardDraft={
        can.discardDraft
          ? (keyboard) => actions.discardDraft(id, keyboard)
          : undefined
      }
      onDropFiles={
        can.dropFiles && depth === 0
          ? (files) => actions.dropFiles(id, files)
          : undefined
      }
      onToggleTree={() => actions.toggleTree(id)}
      onTogglePin={canPin ? () => actions.togglePin(id) : undefined}
      onToggleArchive={
        depth === 0 && !row.archivedWith
          ? () => actions.toggleArchive(id)
          : undefined
      }
      snooze={
        can.snooze && depth === 0 && !row.archived
          ? {
              asleep,
              hold: snoozeHold,
              onSnooze: (to, keyboard) => actions.snooze(id, to, keyboard),
              onWake: snoozeHold
                ? undefined
                : (keyboard) => actions.wake(id, keyboard),
            }
          : undefined
      }
      group={
        can.group && groupable
          ? {
              grouped,
              onAsk: () => actions.askGroup(id),
              onLeave: (keyboard) => actions.leaveGroup(id, keyboard),
              onDragStart: can.dragToGroup
                ? (event) => actions.dragStart(id, event)
                : undefined,
            }
          : undefined
      }
      reorder={
        reorderIn === undefined
          ? undefined
          : {
              dragging,
              canMoveUp,
              canMoveDown,
              onDragStart: (event) => reorder()?.onDragStart(event),
              onDragOver: (event) => reorder()?.onDragOver(event),
              onDrop: (event) => reorder()?.onDrop(event),
              onDragEnd: () => reorder()?.onDragEnd(),
              onMove: (step) => reorder()?.onMove(step),
            }
      }
    />
  )
  if (!view?.touch) return drawn
  const alone = depth === 0
  return (
    <SwipeableRow
      title={conversation.title}
      chat={{
        archived: row.archived,
        asleep,
        pinned: row.pinned,
        canArchive: alone && !row.archivedWith,
        canSnooze: alone && can.snooze && !snoozeHold,
        canWake: can.snooze && !snoozeHold,
        canPin,
      }}
      onArchive={(archived) => actions.toggleArchive(id, archived)}
      onTogglePin={() => actions.togglePin(id)}
      onSnooze={(to, keyboard) => actions.snooze(id, to, keyboard)}
      onWake={() => actions.wake(id, false)}
    >
      {drawn}
    </SwipeableRow>
  )
})
