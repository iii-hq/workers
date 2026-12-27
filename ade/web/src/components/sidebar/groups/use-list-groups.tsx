import { type ReactNode, useMemo, useState } from 'react'
import type { ArchiveHold } from '@/lib/archive-hold'
import { type ChatGroup, chatGroupsOf, groupErrorText } from '@/lib/chat-groups'
import {
  type ConversationGroup,
  normalizeProjectPath,
} from '@/lib/conversation-groups'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'
import type { GroupActions } from '../../chat/use-group-actions'
import type { SnoozeActions } from '../../chat/use-snooze-actions'
import { archiveSeveral, fromTheLastPin } from '../archive-several'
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
  held,
  pinned,
  archivedIds,
  archiveHolds,
  onPin,
  onArchive,
  onNewChat,
  awakeOrder,
  onDragOverGroup,
}: {
  /** Absent on an engine without groups. */
  actions: GroupActions | undefined
  snooze: SnoozeActions | undefined
  /** Every chat this list knows, the archived ones too. */
  held: readonly Conversation[]
  pinned: ReadonlySet<string>
  archivedIds: ReadonlySet<string>
  archiveHolds: ReadonlyMap<string, ArchiveHold>
  /** Pin or unpin a chat, archive one, each with its undo. */
  onPin: (id: string) => void
  /** `refused`: called with why it was not, in place of saying so. */
  onArchive: (id: string, refused: (error: unknown) => void) => void
  onNewChat: ((group: ChatGroup, folder?: string) => void) | undefined
  awakeOrder: () => readonly string[]
  onDragOverGroup: () => void
}) {
  const available = actions?.available === true
  const groups = useMemo(
    () => chatGroupsOf(available ? held : NO_CHATS),
    [available, held],
  )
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
    onEnterGroup: onDragOverGroup,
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
  })

  /** What the menu of a group's heading does with the chats under it. */
  const headerActions = ({
    chatGroup,
    roots,
  }: ConversationGroup & { chatGroup: ChatGroup }): GroupHeaderActions => {
    const chats = roots.map((node) => node.conversation)
    const pins = chats.filter((c) => pinned.has(c.id))
    return {
      onNewChat:
        onNewChat && ((folder?: string) => onNewChat(chatGroup, folder)),
      onTogglePin: () => {
        const all = pins.length > 0 ? fromTheLastPin(pins, pinned) : chats
        for (const chat of all) onPin(chat.id)
      },
      onSnooze: snooze?.available
        ? (to, keyboard) =>
            snooze.snooze(
              chats.map((c) => c.id),
              to,
              { order: awakeOrder(), keyboard },
            )
        : undefined,
      onArchive: () =>
        archiveSeveral(chats, {
          holds: archiveHolds,
          pinned,
          archivedIds,
          archive: onArchive,
        }),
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
    askAdd: (ids: readonly string[], onDone?: () => void) => {
      const [from, ...more] = new Map(
        ids.map((id) => [groupOf(id)?.id, groupOf(id)]),
      ).values()
      ask({
        kind: 'add',
        chats: ids,
        from: more.length === 0 ? from : undefined,
        onDone,
      })
    },
    leave: (ids: readonly string[], keyboard: boolean) =>
      actions?.leave(ids, keyboard),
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
