import uiClasses from '@iii-dev/console-ui/ui-classes'
import {
  createContext,
  memo,
  useContext,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { ConversationRow } from '@/components/sidebar/ConversationRow'
import { shortAge } from '@/lib/short-age'
import { ConsoleScope } from '@/lib/ui-scope'
import { cn } from '@/lib/utils'
import type { Conversation } from '@/types/chat'
import type { ListProps } from './ChatListPart'

/** Everything a row draws. It redraws when one of these changed, not when any
 *  chat did: a reply being written touches one row. */
interface RowState {
  conversation: Conversation
  /** What a sub-agent's row reads from the chats above it: which agent runs
   *  them and what is stored with them, not what they are writing. */
  above: readonly unknown[]
  age: string
  active: boolean
  unseen: boolean
  pinned: boolean
  /** Filed under Archived, by itself or with its project. */
  archived: boolean
  archivedItself: boolean
  narrow: boolean
  agentSwitch: boolean
  projects: ListProps['chatProjects']
}

interface Filing {
  pinned: ReadonlySet<string>
  archived: ReadonlySet<string>
  archivedChats: ReadonlySet<string>
  togglePin: (id: string) => void
  toggleArchiveChat: (id: string) => void
}

interface Rows {
  subscribe(listener: () => void): () => void
  state(id: string): RowState | undefined
  /** The newest props on screen, read when a row acts. */
  list(): ListProps
  /** The props its state is from, read when a row draws. */
  drawn(): ListProps
  togglePin(id: string): void
  toggleArchive(id: string): void
}

export const RowsContext = createContext<Rows | null>(null)

/** The console's own row, with its menu, for any list to place. */
export const Row = memo(function Row({ chatId }: { chatId: string }) {
  const rows = useContext(RowsContext)
  if (!rows) throw new Error('Row belongs inside a chat list')
  const [, redraw] = useState(() => rows.state(chatId))
  // A layout effect: the list tells its rows in its own, which comes after,
  // so a change is on screen with the draw that brought it.
  useLayoutEffect(() => {
    const read = () => redraw(rows.state(chatId))
    read()
    return rows.subscribe(read)
  }, [rows, chatId])
  const state = rows.state(chatId)
  if (!state) return null
  const list = rows.drawn()
  const main = !state.conversation.parentId
  return (
    // The row takes its measures from the tree around it.
    <div
      className={cn(uiClasses.tree, 'conversation-tree')}
      data-narrow={state.narrow || undefined}
    >
      <ConsoleScope>
        <ConversationRow
          conversation={state.conversation}
          conversations={list.conversations}
          active={state.active}
          onSelect={() => rows.list().onSelect(chatId)}
          onRename={(title) => rows.list().onRename(chatId, title)}
          onRemove={() => rows.list().onRemove(chatId)}
          onSaveDetails={
            list.onSaveDetails
              ? (draft) => rows.list().onSaveDetails?.(chatId, draft)
              : undefined
          }
          // As in the ADE's own list: its place under a chat, and no project of
          // its own.
          depth={main ? 0 : 1}
          projects={main ? state.projects : undefined}
          onMoveToProject={
            main && state.projects && list.onMoveToProject
              ? (projectId) => rows.list().onMoveToProject?.(chatId, projectId)
              : undefined
          }
          agentSwitch={state.agentSwitch}
          finishedUnseen={state.unseen}
          pinned={state.pinned}
          onTogglePin={
            state.archived ? undefined : () => rows.togglePin(chatId)
          }
          archived={state.archivedItself}
          onToggleArchive={main ? () => rows.toggleArchive(chatId) : undefined}
        />
      </ConsoleScope>
    </div>
  )
})

export function useRows(props: ListProps, filing: Filing): Rows {
  const now = useRef({ props, filing })
  const [store] = useState(() => {
    const listeners = new Set<() => void>()
    let states: ReadonlyMap<string, RowState> = new Map()
    let taken = props
    const rows: Rows = {
      subscribe(listener) {
        listeners.add(listener)
        return () => listeners.delete(listener)
      },
      state: (id) => states.get(id),
      list: () => now.current.props,
      drawn: () => taken,
      togglePin: (id) => now.current.filing.togglePin(id),
      toggleArchive(id) {
        const { pinned, archivedChats, togglePin, toggleArchiveChat } =
          now.current.filing
        // An archived chat leaves Pinned too: it is out of the way.
        if (!archivedChats.has(id) && pinned.has(id)) togglePin(id)
        toggleArchiveChat(id)
      },
    }
    return {
      rows,
      /** Draws may be thrown away: it only derives from what it is given. */
      take(props: ListProps, filing: Filing) {
        const byId = new Map(props.conversations.map((c) => [c.id, c]))
        const next = new Map<string, RowState>()
        for (const given of props.conversations) {
          const { id, parentId } = given
          const old = states.get(id)
          // A chat that waits for an observer comes as a new object each time.
          const conversation =
            old && sameChat(old.conversation, given) ? old.conversation : given
          const state: RowState = {
            conversation,
            above: aboveOf(parentId, byId),
            age: shortAge(conversation.updatedAt),
            active: id === props.activeId,
            unseen: props.finishedUnseen?.has(id) ?? false,
            pinned: filing.pinned.has(id),
            archived: filing.archived.has(id),
            archivedItself: filing.archivedChats.has(id),
            narrow: props.narrow ?? false,
            agentSwitch: props.agentSwitch ?? false,
            projects: props.chatProjects,
          }
          next.set(id, old && same(old, state) ? old : state)
        }
        states = next
        taken = props
      },
      tell() {
        for (const listener of [...listeners]) listener()
      },
    }
  })
  store.take(props, filing)
  useLayoutEffect(() => {
    now.current = { props, filing }
    store.tell()
  })
  return store.rows
}

const NOTHING_ABOVE: readonly unknown[] = []

function aboveOf(
  parentId: string | undefined,
  byId: ReadonlyMap<string, Conversation>,
): readonly unknown[] {
  if (!parentId) return NOTHING_ABOVE
  const above: unknown[] = []
  const seen = new Set<string>()
  let chat = byId.get(parentId)
  while (chat && !seen.has(chat.id)) {
    seen.add(chat.id)
    above.push(chat.id, chat.harness, chat.sessionMetadata)
    chat = chat.parentId ? byId.get(chat.parentId) : undefined
  }
  return above
}

function sameChat(a: Conversation, b: Conversation): boolean {
  const fields = Object.keys(b) as (keyof Conversation)[]
  return (
    a === b ||
    (fields.length === Object.keys(a).length &&
      fields.every((field) => a[field] === b[field]))
  )
}

function same(a: RowState, b: RowState): boolean {
  return (Object.keys(b) as (keyof RowState)[]).every((key) =>
    key === 'above'
      ? a.above.length === b.above.length &&
        a.above.every((value, index) => value === b.above[index])
      : a[key] === b[key],
  )
}
