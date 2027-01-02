import { BookmarkPlus, PanelLeft, Trash2 } from '@iii-workers/icons'
import { memo } from 'react'
import {
  conversationHarnessId,
  type HarnessCatalog,
  harnessEntry,
} from '@/lib/harnesses'
import { type ItemMenuEntry, menuIcons } from '../context-items-rows'
import type { LineageRowKind } from './lineage-tree'
import type { SideThreadOpenIntent } from './sideThread'
import { ThreadRelationshipRow } from './ThreadRelationshipRow'
import { THREAD_DETAILS_PANEL_ICON_CLASS } from './threadDetailsPanelStyles'
import type { ThreadShell } from './threadRelationships'
import { canStop, isStopping } from './use-stop-subagent'

/** What the list does for its rows; the same object on every render. */
export interface LineageActions {
  open: (
    row: Pick<LineageRowProps, 'threadId' | 'kind' | 'own'>,
    intent: SideThreadOpenIntent,
  ) => void
  stop: (threadId: string) => void
  keep: (threadId: string) => void
  remove: (threadId: string) => void
  /** "Show in conversation", for a chat whose start is in the transcript. */
  showEntries: (thread: ThreadShell) => readonly ItemMenuEntry[]
}

export interface LineageRowProps {
  threadId: string
  kind: LineageRowKind
  /** This conversation's own side chat: it can be kept and deleted. */
  own: boolean
  thread: ThreadShell | null
  status: string | null
  catalog: HarnessCatalog
  parentWorkingDir: string | null
  current: boolean
  stopping: boolean
  actions: LineageActions
}

/**
 * A row of the list, with what this conversation offers on it. Memoized: every
 * piece of a streamed reply makes the family anew, and only a chat that
 * changed is drawn again.
 */
export const LineageRow = memo(function LineageRow({
  threadId,
  kind,
  own,
  thread,
  status,
  catalog,
  parentWorkingDir,
  current,
  stopping,
  actions,
}: LineageRowProps) {
  const open = (intent: SideThreadOpenIntent) =>
    actions.open({ threadId, kind, own }, intent)
  const harness = thread?.conversation
    ? harnessEntry(catalog, conversationHarnessId(thread.conversation))
    : undefined
  const stoppable =
    kind === 'subagent' &&
    thread !== null &&
    canStop(thread) &&
    harness?.capabilities.stop !== false
  return (
    <ThreadRelationshipRow
      threadId={threadId}
      kind={kind}
      thread={thread}
      status={status}
      harness={harness}
      parentWorkingDir={parentWorkingDir}
      current={current}
      onOpen={open}
      onStop={stoppable ? () => actions.stop(threadId) : undefined}
      stopping={stopping || (thread !== null && isStopping(thread))}
      menu={() => [
        {
          label: 'Open beside',
          icon: menuIcons.open,
          onSelect: () => open('panel'),
        },
        {
          label: 'Open in the main chat',
          icon: (
            <PanelLeft
              aria-hidden
              className={THREAD_DETAILS_PANEL_ICON_CLASS}
            />
          ),
          onSelect: () => open('main'),
        },
        ...(thread ? actions.showEntries(thread) : []),
        // Merging a fork back into its source goes here: on a `fork` row, and
        // on the `parent` row of a fork, where T3 Code has its button.
        ...(own
          ? [
              {
                label: 'Keep as a conversation',
                icon: (
                  <BookmarkPlus
                    aria-hidden
                    className={THREAD_DETAILS_PANEL_ICON_CLASS}
                  />
                ),
                onSelect: () => actions.keep(threadId),
              },
              {
                label: 'Delete…',
                icon: (
                  <Trash2
                    aria-hidden
                    className={THREAD_DETAILS_PANEL_ICON_CLASS}
                  />
                ),
                onSelect: () => actions.remove(threadId),
              },
            ]
          : []),
      ]}
    />
  )
}, sameRow)

function sameRow(before: LineageRowProps, after: LineageRowProps): boolean {
  return (
    sameFields({ ...before, thread: null }, { ...after, thread: null }) &&
    sameThread(before.thread, after.thread)
  )
}

/** The family is worked out anew each time: its chats are compared by what they say. */
function sameThread(a: ThreadShell | null, b: ThreadShell | null): boolean {
  if (a === b) return true
  if (!a || !b) return false
  return (
    sameFields({ ...a, lineage: null }, { ...b, lineage: null }) &&
    sameFields(a.lineage, b.lineage)
  )
}

function sameFields(a: object, b: object): boolean {
  const left = Object.entries(a)
  const right = new Map(Object.entries(b))
  return (
    left.length === right.size &&
    left.every(([key, value]) => Object.is(value, right.get(key)))
  )
}
