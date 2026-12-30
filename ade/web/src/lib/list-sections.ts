/**
 * Where each chat of the list stands: what the person put aside comes out of
 * the grouping they chose, and stands in sections of its own below it.
 *
 * The first that fits wins: archived, snoozed, settled, in a group (which
 * stands under Pinned with one pinned chat in it), pinned, at work, then
 * today's grouping (`conversation-groups`).
 */
import type { ChatProject } from './backend/projects'
import { chatGroupKey, chatGroupsOf } from './chat-groups'
import {
  applySavedOrder,
  type ChatListArrangement,
} from './chat-list-arrangement'
import type { ChatSnooze } from './chat-snooze'
import {
  ARCHIVED_GROUP_KEY,
  type ConversationGroup,
  type ConversationGrouping,
  groupConversationRoots,
  isFiledAway,
  PINNED_GROUP_KEY,
} from './conversation-groups'
import {
  type ConvNode,
  flattenConversationTree,
  isInactiveToggle,
  type TreeRow,
} from './conversation-tree'

export const SNOOZED_GROUP_KEY = 'snoozed'
export const SETTLED_GROUP_KEY = 'settled'
export const WORKING_GROUP_KEY = 'working'

/** Sections that stand aside start folded; the rest starts open. */
export function startsFolded(
  group: Pick<ConversationGroup, 'archived' | 'shelf' | 'chatGroup'>,
): boolean {
  return (
    group.archived === true || (group.shelf !== undefined && !group.chatGroup)
  )
}

/** What a folded section still shows: the open chat, under its main one. */
export function openRows(
  roots: readonly ConvNode[],
  openId: string | null,
): TreeRow[] {
  if (openId === null) return []
  const holds = (node: ConvNode): boolean =>
    node.conversation.id === openId || node.children.some(holds)
  const root = roots.find(holds)
  return root
    ? flattenConversationTree([root], new Set(), new Set(), openId).flatMap(
        (row) =>
          !isInactiveToggle(row) &&
          (row.depth === 0 || row.conversation.id === openId)
            ? // Its sub-agents are folded away with the rest: no caret for them.
              [{ ...row, hasChildren: false }]
            : [],
      )
    : []
}

export interface ListPlaces {
  /** The snooze of each main row that is asleep, or whose main chat is. */
  asleep: ReadonlyMap<string, ChatSnooze>
  /** Since when each main row is settled, or its main chat. */
  settled?: ReadonlyMap<string, number>
  /** Show a group's heading under Settled when it has left the main list. */
  expandSettled?: boolean
  /** The chats of the Working section, each with its place, the newest on top.
   *  None that stands elsewhere is in it; empty while it is off. */
  working: ReadonlyMap<string, number>
  /** The groups in the order that a drag would give them. */
  groupOrder?: readonly string[]
}

/** The person's groups with the chats that stand in them, in their order. */
function groupSections(
  nodes: readonly ConvNode[],
  pinned: ReadonlySet<string>,
  order: readonly string[] | undefined,
): ConversationGroup[] {
  const groups = chatGroupsOf(nodes.map((node) => node.conversation))
  const sections = groups.map((chatGroup) => {
    const roots = nodes.filter(
      (node) => node.conversation.chatGroup?.id === chatGroup.id,
    )
    return {
      key: chatGroupKey(chatGroup.id),
      label: chatGroup.name,
      roots,
      chatGroup,
      lifted: roots.some((node) => pinned.has(node.conversation.id)),
    }
  })
  return applySavedOrder(sections, (section) => section.key, order)
}

const NONE_SETTLED: ReadonlyMap<string, number> = new Map()

export const NO_PLACES: ListPlaces = { asleep: new Map(), working: new Map() }

/** The first to wake first, those without a time last, then the newest. */
function byWakeTime(asleep: ListPlaces['asleep']) {
  const until = (node: ConvNode) =>
    asleep.get(node.conversation.id)?.until ?? Number.MAX_SAFE_INTEGER
  return (a: ConvNode, b: ConvNode) =>
    until(a) - until(b) || b.conversation.updatedAt - a.conversation.updatedAt
}

export function listSections(
  roots: ConvNode[],
  grouping: ConversationGrouping,
  now: number,
  pinned: ReadonlySet<string>,
  chatProjects: readonly ChatProject[] | undefined,
  arrangement: ChatListArrangement,
  {
    asleep,
    settled = NONE_SETTLED,
    expandSettled,
    working,
    groupOrder,
  }: ListPlaces = NO_PLACES,
): ConversationGroup[] {
  const filedAway = isFiledAway(arrangement, chatProjects)
  const snoozed: ConvNode[] = []
  const done: ConvNode[] = []
  const atWork: ConvNode[] = []
  const inGroups: ConvNode[] = []
  const rest: ConvNode[] = []
  for (const node of roots) {
    const { id } = node.conversation
    if (filedAway(node)) rest.push(node)
    else if (asleep.has(id)) snoozed.push(node)
    else if (settled.has(id)) done.push(node)
    else if (node.conversation.chatGroup) inGroups.push(node)
    else if (working.has(id)) atWork.push(node)
    else rest.push(node)
  }
  const placeAtWork = (node: ConvNode) => working.get(node.conversation.id) ?? 0
  const groups = groupSections(inGroups, pinned, groupOrder)
  const base = groupConversationRoots(
    rest,
    grouping,
    now,
    pinned,
    chatProjects,
    arrangement,
  )
  const all: ConversationGroup[] = [
    {
      key: WORKING_GROUP_KEY,
      label: 'Working',
      roots: atWork.sort((a, b) => placeAtWork(b) - placeAtWork(a)),
      shelf: 'working',
    },
    {
      key: SNOOZED_GROUP_KEY,
      label: 'Snoozed',
      roots: snoozed.sort(byWakeTime(asleep)),
      shelf: 'snoozed',
    },
    {
      key: SETTLED_GROUP_KEY,
      label: 'Settled',
      // The last settled on top.
      roots: done.sort(
        (a, b) =>
          (settled.get(b.conversation.id) ?? 0) -
          (settled.get(a.conversation.id) ?? 0),
      ),
      shelf: 'settled',
    },
  ]
  const shelves = all.filter((shelf) => shelf.roots.length > 0)
  const shelf = shelves.find((group) => group.key === SETTLED_GROUP_KEY)
  if (shelf && expandSettled) {
    // A group has only one menu. While some of it is still open, its heading
    // stays there and its settled chats stand on their own here.
    const open = new Set(groups.map((group) => group.chatGroup?.id))
    const grouped = (node: ConvNode) => {
      const id = node.conversation.chatGroup?.id
      return id !== undefined && !open.has(id)
    }
    const together = done.filter(grouped)
    shelf.roots = done.filter((node) => !grouped(node))
    shelf.inGroups = together.length
    for (const group of groupSections(together, pinned, undefined))
      shelves.push({ ...group, shelf: 'settled' })
  }
  const lifted = groups.filter((group) => group.lifted)
  const [pins, others] =
    base[0]?.key === PINNED_GROUP_KEY
      ? [base[0], base.slice(1)]
      : [{ key: PINNED_GROUP_KEY, label: 'Pinned', roots: [] }, base]
  const sections: ConversationGroup[] =
    groups.length === 0
      ? base
      : [
          ...(pins.roots.length > 0 || lifted.length > 0
            ? [
                {
                  ...pins,
                  inGroups: lifted.reduce((n, g) => n + g.roots.length, 0),
                },
              ]
            : []),
          ...lifted,
          ...groups.filter((group) => !group.lifted),
          ...others,
        ]
  if (shelves.length === 0) return sections
  const end = sections.findIndex((group) => group.key === ARCHIVED_GROUP_KEY)
  const at = end === -1 ? sections.length : end
  return [...sections.slice(0, at), ...shelves, ...sections.slice(at)]
}
