/**
 * Chat groups: a label the person puts on main chats, whatever their project.
 * The engine keeps it (`session::groups`), and every member carries it whole,
 * so the groups are what the chats at hand say.
 *
 * The rules are T3 Code's (packages/client-runtime/src/state/threadGroups.ts
 * and src/threadGroupEditor.ts at 72387102edd).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: a group has a place and a revision from the engine, so the
 * newest copy is the group and its order is the same on every device.
 */
import { errorCode } from '@iii-dev/console-ui/format'
import type { Conversation } from '@/types/chat'
import { isProjectColor, type ProjectColor } from './backend/projects'
import { errText } from './errors'

/** `metadata.chat_group` of a member. */
export interface ChatGroup {
  readonly id: string
  readonly name: string
  /** One or two letters, or an emoji. */
  readonly icon?: string
  /** A project colour's name. */
  readonly color?: string
  /** Groups are listed by it, the smallest first. */
  readonly position: number
  /** Goes up with each change to the group itself. */
  readonly revision: number
}

/** What a person gives a group. */
export type ChatGroupLook = Pick<ChatGroup, 'name' | 'icon' | 'color'>

export const CHAT_GROUP_NAME_MAX = 80
const GROUP_KEY_PREFIX = 'chat-group:'

/** The section's key in the list. */
export const chatGroupKey = (id: string) => GROUP_KEY_PREFIX + id

export function chatGroupIn(
  metadata: Readonly<Record<string, unknown>> | undefined,
): ChatGroup | undefined {
  const value = metadata?.chat_group as Partial<ChatGroup> | null | undefined
  if (typeof value !== 'object' || value === null) return undefined
  const { id, name, icon, color, position, revision } = value
  if (
    typeof id !== 'string' ||
    typeof name !== 'string' ||
    typeof position !== 'number' ||
    typeof revision !== 'number'
  )
    return undefined
  return {
    id,
    name,
    ...(typeof icon === 'string' ? { icon } : {}),
    ...(typeof color === 'string' ? { color } : {}),
    position,
    revision,
  }
}

/** The same group with the same look and place, whatever its revision. */
export function sameChatGroup(a: ChatGroup, b: ChatGroup): boolean {
  return (
    a.id === b.id &&
    a.name === b.name &&
    a.icon === b.icon &&
    a.color === b.color &&
    a.position === b.position
  )
}

/**
 * The groups these chats are in, in the list's order. A change reaches the
 * members one after the other: until then the newest copy is the group.
 */
export function chatGroupsOf(
  conversations: Iterable<Pick<Conversation, 'chatGroup'>>,
): ChatGroup[] {
  const byId = new Map<string, ChatGroup>()
  for (const { chatGroup } of conversations) {
    if (!chatGroup) continue
    const known = byId.get(chatGroup.id)
    if (!known || chatGroup.revision > known.revision)
      byId.set(chatGroup.id, chatGroup)
  }
  return inOrder(byId.values())
}

export function inOrder(groups: Iterable<ChatGroup>): ChatGroup[] {
  return [...groups].sort(
    (a, b) => a.position - b.position || (a.id < b.id ? -1 : 1),
  )
}

/** The name as it is kept, or `null` when it is none. */
export function chatGroupName(text: string): string | null {
  const name = text.trim()
  return name && [...name].length <= CHAT_GROUP_NAME_MAX ? name : null
}

/** The group with this name, whatever the capitals: there is only one. */
export function groupNamed<Group extends Pick<ChatGroup, 'name'>>(
  groups: readonly Group[],
  text: string,
): Group | undefined {
  const name = text.trim().toLowerCase()
  return groups.find((group) => group.name.toLowerCase() === name)
}

/** Letters or an emoji as an icon, `undefined` for none, `null` for no icon. */
export function chatGroupIcon(text: string): string | undefined | null {
  const icon = text.normalize('NFKC').trim()
  if (!icon) return undefined
  const signs = [...new Intl.Segmenter().segment(icon)]
  const fits =
    signs.length <= 2 && [...icon].length <= 16 && !/[\s<\p{Cc}]/u.test(icon)
  return fits ? icon.toUpperCase() : null
}

const hasCode = (error: unknown, code: string) =>
  errorCode(error)?.toLowerCase().endsWith(code) === true

/** No chat is in the group any more. */
export const isGroupGone = (error: unknown) => hasCode(error, 'not_found')

/** The group is not as the change expected it. */
export const isGroupChanged = (error: unknown) => hasCode(error, 'conflict')

export const NAME_TAKEN = 'there is already a group with this name'

/** Why the engine refused, without its ids and revisions. */
export function groupErrorText(error: unknown): string {
  if (isGroupGone(error)) return 'it is not there any more'
  if (isGroupChanged(error)) return 'it was changed on another device meanwhile'
  const text = errText(error)
  return /is a group with this name/.test(text) ? NAME_TAKEN : text
}

export function chatGroupColor(
  group: Pick<ChatGroup, 'color'>,
): ProjectColor | undefined {
  return isProjectColor(group.color) ? group.color : undefined
}

/**
 * The places that put `id` before or after `targetId`: one group's as a rule,
 * all of them once two neighbours have no room left between them.
 */
export function chatGroupPlaces(
  groups: readonly ChatGroup[],
  id: string,
  targetId: string,
  place: 'before' | 'after',
): { group: ChatGroup; position: number }[] {
  const all = inOrder(groups)
  const moved = all.find((group) => group.id === id)
  const rest = all.filter((group) => group.id !== id)
  const target = rest.findIndex((group) => group.id === targetId)
  if (!moved || target === -1) return []
  const at = target + (place === 'after' ? 1 : 0)
  if (all.indexOf(moved) === at) return []
  const [before, after] = [rest[at - 1], rest[at]]
  const position = !before
    ? after.position - 1
    : !after
      ? before.position + 1
      : (before.position + after.position) / 2
  if (
    (!before || position > before.position) &&
    (!after || position < after.position)
  )
    return [{ group: moved, position }]
  return [...rest.slice(0, at), moved, ...rest.slice(at)].flatMap(
    (group, index) =>
      group.position === index ? [] : [{ group, position: index }],
  )
}
