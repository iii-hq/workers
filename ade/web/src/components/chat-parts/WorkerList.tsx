import {
  type ComponentType,
  Suspense,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { useUnsentTexts } from '@/hooks/use-unsent-rows'
import { useChatListArrangement } from '@/lib/chat-list-arrangement'
import {
  keepMarkFresh,
  markPartStarting,
  type PartMark,
  type RegisteredChatList,
} from '@/lib/chat-parts'
import { projectGroupKeyOf } from '@/lib/conversation-groups'
import { usePinnedConversations } from '@/lib/pinned-conversations'
import { ExtensionScopeProvider } from '@/lib/ui-scope'
import type { ChatListProps } from '@/types/injectable-ui'
import { LoadMore } from '../sidebar/ConversationSidebar'
import { useUndoableList } from '../sidebar/use-undoable-list'
import type { ListProps } from './ChatListPart'
import { createListItems } from './list-items'
import { Row, RowsContext, useRows } from './Row'
import { Section, SectionsContext } from './Section'
import { PATIENCE_MS, useAfter } from './use-loaded-list'

/** A list a worker draws, with what it gets and the scope of its styles. */
export function WorkerList({
  part,
  Body,
  revision,
  place,
  waiting,
  onDrawn,
  onStuck,
  ...props
}: ListProps & {
  part: RegisteredChatList
  /** Memoized: it draws again only when something it gets changed. */
  Body: ComponentType<ChatListProps>
  /** Which code `Body` is. */
  revision: string
  /** Names this place in the mark of its draw. */
  place: string
  waiting: ReadonlySet<string>
  /** `Body` is on the page: not what stands there while it waits. */
  onDrawn: () => void
  /** It waits for something of its own, longer than the place does. */
  onStuck: () => void
}) {
  const pins = usePinnedConversations()
  const filing = useChatListArrangement()
  const { archivedChats, archivedGroups } = filing
  const undoable = useUndoableList(pins, filing)
  const { conversations, finishedUnseen, activeId, chatProjects } = props
  /* As the ADE's own list files them: a chat by itself, or with its project.
     A sub-agent goes with its main chat. */
  const archived = useMemo(() => {
    const byId = new Map(conversations.map((c) => [c.id, c]))
    const filed = new Set<string>()
    for (const conversation of conversations) {
      let main = conversation
      const seen = new Set<string>()
      while (main.parentId && !seen.has(main.id)) {
        seen.add(main.id)
        const parent = byId.get(main.parentId)
        if (!parent) break
        main = parent
      }
      const project = projectGroupKeyOf(
        { conversation: main, children: [], depth: 0 },
        chatProjects,
      )
      if (
        archivedChats.has(main.id) ||
        (project !== null && archivedGroups.has(project))
      )
        filed.add(conversation.id)
    }
    return filed
  }, [conversations, chatProjects, archivedChats, archivedGroups])
  const [toItems] = useState(createListItems)
  const chats = useMemo(
    () =>
      toItems(conversations, {
        unseen: finishedUnseen,
        pinned: pins.pinned,
        archived,
        waiting,
      }),
    [toItems, conversations, finishedUnseen, pins.pinned, archived, waiting],
  )
  const projects = useMemo(
    () =>
      (chatProjects ?? []).map(({ id, name, color, folders }) => ({
        id,
        name,
        color,
        folders: [...folders],
      })),
    [chatProjects],
  )
  const unsent = useUnsentTexts(conversations, activeId)
  const rows = useRows(props, {
    pinned: pins.pinned,
    archived,
    archivedChats,
    unsent,
    togglePin: undoable.pin,
    toggleArchive: undoable.archive,
  })
  const narrow = props.narrow ?? false
  const sections = useMemo(
    () => ({ list: part.key, chats, narrow }),
    [part.key, chats, narrow],
  )
  const latest = useRef<ListProps>(props)
  useLayoutEffect(() => {
    latest.current = props
  })
  // One object for the list's whole life: what it does is always the newest.
  const [actions] = useState<ChatListProps['actions']>(() => ({
    open: (id) => latest.current.onSelect(id),
    create: (folder) =>
      folder
        ? latest.current.onCreateInProject?.(folder)
        : latest.current.onCreate?.(),
  }))
  const [mark] = useState(() => markPartStarting(part.key, revision, place))
  // Gone before it was drawn: nothing hangs.
  useEffect(() => {
    mark.renew()
    return mark.rest
  }, [mark])
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-y-auto overscroll-contain">
      <ExtensionScopeProvider scope={part.scope}>
        <div data-iii-ui={part.scope} className="flex flex-1 flex-col">
          <RowsContext.Provider value={rows}>
            <SectionsContext.Provider value={sections}>
              <Suspense fallback={<Waits mark={mark} onStuck={onStuck} />}>
                <Body
                  chats={chats}
                  activeId={activeId}
                  projects={projects}
                  narrow={narrow}
                  actions={actions}
                  Row={Row}
                  Section={Section}
                />
                <Drawn
                  onDrawn={() => {
                    mark.end()
                    onDrawn()
                  }}
                />
              </Suspense>
            </SectionsContext.Provider>
          </RowsContext.Provider>
        </div>
      </ExtensionScopeProvider>
      {/* Older chats: a list gets those that were loaded. */}
      {props.onLoadMore ? <LoadMore onLoadMore={props.onLoadMore} /> : null}
    </div>
  )
}

/** Beside `Body` in its boundary, so it is there no sooner than `Body` is. */
function Drawn({ onDrawn }: { onDrawn: () => void }) {
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, for the first draw.
  useLayoutEffect(() => onDrawn(), [])
  return null
}

function Waits({ mark, onStuck }: { mark: PartMark; onStuck: () => void }) {
  useAfter(PATIENCE_MS, onStuck)
  useEffect(() => keepMarkFresh(mark), [mark])
  return <div className="min-h-0 flex-1" aria-busy="true" />
}
