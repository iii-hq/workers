/**
 * The groups the engine keeps (`session::groups`), for `useChatPlacement`: what
 * this client knows of them, and the calls. Every member carries its group
 * whole, so one change of a group is one call and one event for each member.
 */
import { useCallback, useMemo, useSyncExternalStore } from 'react'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import { type ChatGroup, chatGroupIn, sameChatGroup } from '@/lib/chat-groups'
import { joinedCopies } from '@/lib/joined-copies'
import {
  createSessionMarks,
  type MarkResult,
  type SessionMarks,
} from '@/lib/session-marks'
import {
  assignChatGroup,
  type ChatGroupMembers,
  deleteChatGroup,
  listChatGroups,
  listGroupedSessions,
  saveChatGroup,
} from '@/lib/sessions/api'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Conversation } from '@/types/chat'
import { usePlacedSessions } from './use-placed-sessions'

export interface ChatGrouping {
  /** The engine keeps groups. */
  available: boolean
  /**
   * Make `group`, or change it, and take `joining` in. `over` is the group as
   * it stood when the change was made: another device's change since then
   * refuses this one, and `NOT_THERE` refuses it when there is such a group.
   * All of it shows at once and is taken back on a refusal.
   */
  save: (
    group: ChatGroup,
    joining: readonly string[],
    over?: Pick<ChatGroup, 'revision'>,
  ) => Promise<MarkResult>
  /** Move chats into a group, or out of theirs. */
  assign: (
    ids: readonly string[],
    group: ChatGroup | undefined,
  ) => Promise<MarkResult>
  /** Take the group off its members. `members`: who had it and has it no more,
   *  also when it failed halfway. */
  remove: (group: ChatGroup) => Promise<MarkResult & { members: string[] }>
  /** Every group there is, also one whose chats are all archived. */
  list: () => Promise<ChatGroupMembers[]>
}

/** For making a group: only where there is none with its id. */
export const NOT_THERE: Pick<ChatGroup, 'revision'> = { revision: 0 }

/** An engine that keeps none. */
export const NO_GROUPING: ChatGrouping = {
  available: false,
  save: async () => ({}),
  assign: async () => ({}),
  remove: async () => ({ members: [] }),
  list: async () => [],
}

export const groupMarks = (soon: (run: () => void) => void) =>
  createSessionMarks<ChatGroup>({
    soon,
    of: chatGroupIn,
    same: (a, b) => sameChatGroup(a, b) && a.revision === b.revision,
  })

/** One change after the other: a move and its undo touch the same groups. */
const CALLS = 'groups'

const withGroup = joinedCopies<ChatGroup | undefined>((c, chatGroup) => ({
  ...c,
  chatGroup,
}))

export function useChatGrouping({
  groups,
  enabled,
  listReads,
  isArchived,
  beginRead,
  readAgain,
}: {
  groups: SessionMarks<ChatGroup>
  enabled: boolean
  listReads: number
  isArchived: (id: string) => boolean
  beginRead: () => (metas: readonly SessionMeta[]) => void
  readAgain: (id: string) => void
}) {
  const available = useKnownChatCapabilities().chatGroups && enabled
  const version = useSyncExternalStore(groups.subscribe, groups.getSnapshot)
  usePlacedSessions({
    enabled: available,
    listReads,
    list: listGroupedSessions,
    marks: groups,
    holds: (id) => !isArchived(id),
    beginRead,
    readAgain,
  })

  const ask = useCallback(
    (
      wanted: ReadonlyMap<string, ChatGroup | undefined>,
      call: () => Promise<Iterable<[string, ChatGroup | undefined]>>,
    ) =>
      groups.ask(
        CALLS,
        wanted,
        async (began) => groups.learn(await call(), began),
        // One read says it of all of them.
        async () => {
          const began = groups.begin()
          const now = new Map<string, ChatGroup>()
          for (const { session_ids, ...group } of await listChatGroups())
            for (const id of session_ids) now.set(id, group)
          groups.learn(
            [...new Set([...wanted.keys(), ...now.keys()])].map(
              (id): [string, ChatGroup | undefined] => [id, now.get(id)],
            ),
            began,
          )
        },
        (id) => {
          const [is, asked] = [groups.known(id), wanted.get(id)]
          return is && asked ? sameChatGroup(is, asked) : is === asked
        },
      ),
    [groups],
  )

  const grouping = useMemo<ChatGrouping>(() => {
    const membersOf = (id: string) =>
      groups.marked().filter((member) => groups.get(member)?.id === id)
    return {
      available,
      save(group, joining, over) {
        const { id, name, icon, color, position } = group
        const next = { ...group, revision: (over?.revision ?? 0) + 1 }
        const members = [...new Set([...membersOf(id), ...joining])]
        return ask(new Map(members.map((member) => [member, next])), () =>
          saveChatGroup({
            group_id: id,
            name,
            icon,
            color,
            position,
            revision: over?.revision,
            session_ids: joining,
          }).then(({ group: saved, missing }) =>
            members.map((member): [string, ChatGroup | undefined] => [
              member,
              missing.includes(member) ? undefined : saved,
            ]),
          ),
        )
      },
      assign(ids, group) {
        return ask(new Map(ids.map((id) => [id, group])), () =>
          assignChatGroup(ids, group?.id).then(({ missing }) =>
            ids.map((id): [string, ChatGroup | undefined] => [
              id,
              missing.includes(id) ? undefined : group,
            ]),
          ),
        )
      },
      async remove(group) {
        const before = membersOf(group.id)
        let members = before
        const result = await ask(
          new Map(members.map((member) => [member, undefined])),
          () =>
            deleteChatGroup(group.id).then(({ session_ids }) => {
              members = session_ids
              return session_ids.map((id): [string, undefined] => [
                id,
                undefined,
              ])
            }),
        )
        if (result.error !== undefined)
          members = before.filter((id) => groups.known(id)?.id !== group.id)
        return { ...result, members }
      },
      list: listChatGroups,
    }
  }, [available, ask, groups])

  const grouped = useCallback(
    (list: Conversation[]): Conversation[] => {
      void version
      if (!available) return list
      let changed = false
      const next = list.map((c) => {
        const group = groups.get(c.id)
        if (group === undefined && c.chatGroup === undefined) return c
        changed = true
        return withGroup(c, group)
      })
      return changed ? next : list
    },
    [available, groups, version],
  )
  return { grouping, grouped }
}
