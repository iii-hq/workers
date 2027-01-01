import { type ReactNode, useMemo, useState } from 'react'
import { isChildSession } from '@/lib/archive-calls'
import type { ArchiveHold } from '@/lib/archive-hold'
import { type ChatGroup, chatGroupsOf, groupErrorText } from '@/lib/chat-groups'
import { settledChats } from '@/lib/chat-settled'
import {
  type ConversationGroup,
  normalizeProjectPath,
} from '@/lib/conversation-groups'
import type { ConvNode } from '@/lib/conversation-tree'
import { errText } from '@/lib/errors'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'
import type { GroupActions } from '../../chat/use-group-actions'
import type { SettleActions } from '../../chat/use-settle-actions'
import type { SnoozeActions } from '../../chat/use-snooze-actions'
import type { ProjectMoves } from '../projects/use-project-moves'
import {
  AddToGroupDialog,
  EditGroupDialog,
  type GroupRequest,
} from './GroupDialog'
import type { GroupHeaderActions } from './GroupHeader'
import { useGroupDrag } from './use-group-drag'

const NO_CHATS: readonly Conversation[] = []

/** Everything the chat list does with the person's groups. */
export function useListGroups({
  actions,
  snooze,
  settle,
  held,
  pinned,
  archivedIds,
  filedAway,
  archiveHolds,
  onPin,
  onArchive,
  onNewChat,
  awakeOrder,
  projects,
  onDragOver,
}: {
  /** Absent on an engine without groups. */
  actions: GroupActions | undefined
  snooze: SnoozeActions | undefined
  settle: SettleActions | undefined
  /** Every chat this list knows, the archived ones too. */
  held: readonly Conversation[]
  pinned: ReadonlySet<string>
  archivedIds: ReadonlySet<string>
  /** Whether a chat stands under Archived, by itself or with its project. */
  filedAway: (node: ConvNode) => boolean
  archiveHolds: ReadonlyMap<string, ArchiveHold>
  /** Pin or unpin a chat, archive one, each with its undo. */
  onPin: (id: string) => void
  /** `refused`: called with why it was not, in place of saying so. */
  onArchive: (id: string, refused: (error: unknown) => void) => void
  onNewChat: ((group: ChatGroup, folder?: string) => void) | undefined
  awakeOrder: () => readonly string[]
  projects: ProjectMoves
  /** A dragged chat came over another group or project. */
  onDragOver: () => void
}) {
  const available = actions?.available === true
  const groups = useMemo(
    () => chatGroupsOf(available ? held : NO_CHATS),
    [available, held],
  )
  // A filter or a snooze can put some members out of sight.
  const members = useMemo(() => {
    const byGroup = new Map<string, Conversation[]>()
    if (!available) return byGroup
    for (const chat of held) {
      if (!chat.chatGroup || isChildSession(chat)) continue
      if (filedAway({ conversation: chat, depth: 0, children: [] })) continue
      const { id } = chat.chatGroup
      const list = byGroup.get(id)
      if (list) list.push(chat)
      else byGroup.set(id, [chat])
    }
    return byGroup
  }, [available, held, filedAway])
  const settledNow = useMemo(() => settledChats(held), [held])
  const groupOf = (id: string) => held.find((c) => c.id === id)?.chatGroup
  /* The last request stays for the dialog's way out. */
  const [asked, setAsked] = useState<{
    key: number
    open: boolean
    request: GroupRequest
  } | null>(null)
  const ask = (request: GroupRequest) =>
    setAsked((last) => ({ key: (last?.key ?? 0) + 1, open: true, request }))

  const drag = useGroupDrag({
    groupOf: (id) => groupOf(id)?.id,
    mayJoin: (id) => {
      const chat = held.find((c) => c.id === id)
      return chat !== undefined && !isChildSession(chat)
    },
    projectOf: projects.of,
    onEnter: onDragOver,
    join: (id, groupId) => {
      const group = groups.find((candidate) => candidate.id === groupId)
      if (!group) return
      void actions?.join(id, group).then(({ error }) => {
        if (error !== undefined)
          tellListFailure(
            `The chat did not join “${group.name}”: ${groupErrorText(error)}`,
          )
      })
    },
    leave: (id) => actions?.leave(id),
    toProject: async (id, to, grouped) => {
      // One drop, so one undo.
      const kind = grouped ? `drop:${id}:${to}` : undefined
      const { error, undone } = await projects.move(id, to, kind)
      if (error !== undefined)
        tellListFailure(`The chat was not moved: ${error}`)
      else if (kind && !undone)
        actions?.leave(id, false, { kind, said: projects.said(to) })
    },
  })

  /** What the menu of a group's heading does with the chats under it. */
  const headerActions = ({
    chatGroup,
    roots,
    shelf,
  }: ConversationGroup & { chatGroup: ChatGroup }): GroupHeaderActions => {
    const chats = roots.map((node) => node.conversation)
    const isPinned = (c: Conversation) => pinned.has(c.id)
    // A heading under Settled acts only on the chats there. In the main
    // list a partial group needs both actions, each with its own Undo.
    const all = members.get(chatGroup.id) ?? NO_CHATS
    const open = shelf ? [] : all.filter((c) => !c.settled)
    // One that is settled can still stand here: pinned, at work, or asking.
    const reach = all.filter((c) => !settledNow.has(c.id) || isPinned(c))
    const settled = shelf ? chats : all.filter((c) => c.settled)
    return {
      onNewChat:
        onNewChat && ((folder?: string) => onNewChat(chatGroup, folder)),
      onTogglePin: shelf
        ? undefined
        : () => {
            // As the heading stands, for those out of sight too.
            const has = chats.some(isPinned)
            for (const chat of reach) if (isPinned(chat) === has) onPin(chat.id)
          },
      onSettle:
        settle?.available && open.length > 0
          ? (keyboard) =>
              settle.settle(
                open.map((c) => c.id),
                { keyboard, group: true, order: awakeOrder() },
              )
          : undefined,
      onReopen:
        settle?.available && settled.length > 0
          ? (keyboard) =>
              settle.reopen(
                settled.map((c) => c.id),
                { keyboard, group: true },
              )
          : undefined,
      onSnooze:
        !shelf && snooze?.available
          ? (to, keyboard) =>
              snooze.snooze(
                reach.map((c) => c.id),
                to,
                { order: awakeOrder(), keyboard },
              )
          : undefined,
      onArchive: () => {
        // One that works or asks stays, and is named; the rest goes.
        const stay = new Map<string, string>()
        const tell = (id: string, title: string, why: string) => {
          stay.set(id, `“${title}” ${why}`)
          tellListFailure(`Not archived: ${[...stay.values()].join(', ')}`)
        }
        for (const { id, title } of chats)
          if (!archiveHolds.has(id) && !archivedIds.has(id))
            onArchive(id, (error) => tell(id, title, `(${errText(error)})`))
        for (const { id, title } of chats) {
          const hold = archiveHolds.get(id)
          if (hold)
            tell(id, title, hold === 'work' ? 'still works' : 'waits for you')
        }
      },
      onEdit: () => ask({ kind: 'edit', group: chatGroup }),
      onUngroup: (keyboard) => actions?.ungroup(chatGroup, keyboard),
    }
  }

  let dialog: ReactNode = null
  if (asked && actions) {
    const { key, open, request } = asked
    const shared = {
      open,
      onClose: () => setAsked({ ...asked, open: false }),
      groups,
      actions,
    }
    dialog =
      request.kind === 'add' ? (
        <AddToGroupDialog key={key} {...shared} {...request} />
      ) : (
        <EditGroupDialog key={key} {...shared} {...request} />
      )
  }
  return {
    available,
    drag,
    dialog,
    askAdd: (id: string) => ask({ kind: 'add', chat: id, from: groupOf(id) }),
    leave: (id: string, keyboard: boolean) => actions?.leave(id, keyboard),
    /** One step up or down, or beside another heading. */
    move: (
      key: string,
      targetKey: string,
      place: 'before' | 'after',
      keyOf: (group: ChatGroup) => string,
    ) => {
      const id = groups.find((group) => keyOf(group) === key)?.id
      const target = groups.find((group) => keyOf(group) === targetKey)?.id
      if (id && target) actions?.move(id, target, place)
    },
    headerActions,
  }
}

/** The folders the chats run in, the first one's first. */
export function groupFolders(group: Pick<ConversationGroup, 'roots'>) {
  return [
    ...new Set(
      group.roots.flatMap(
        (node) => normalizeProjectPath(node.conversation.workingDir) ?? [],
      ),
    ),
  ]
}
