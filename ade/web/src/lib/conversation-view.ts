/**
 * The sidebar's list view: which session kinds it shows, how the roots are
 * grouped, how they are ordered, and how much each row says. One persisted record and one "Clear
 * filters" that puts every setting back to its default.
 *
 * The kind filter judges ROOT rows. A spawned sub-agent is a session of its
 * own, but it belongs to the chat that spawned it, so it follows its root's
 * kind (walking `parentId`) rather than its own value: the harness does not
 * stamp a kind on children, and a child must never surface as an orphan
 * "user" chat because its e2e parent was hidden.
 */

import {
  CONVERSATION_KINDS,
  type Conversation,
  type ConversationKind,
  isConversationKind,
} from '@/types/chat'
import {
  CONVERSATION_GROUPING_OPTIONS,
  type ConversationGrouping,
  DEFAULT_CONVERSATION_GROUPING,
  isConversationGrouping,
} from './conversation-groups'
import type { ConvNode } from './conversation-tree'
import { isScheduleChat } from './started-by'

export type ConversationSort = 'activity' | 'created' | 'title'

export const DEFAULT_CONVERSATION_SORT: ConversationSort = 'activity'

export function isConversationSort(value: unknown): value is ConversationSort {
  return value === 'activity' || value === 'created' || value === 'title'
}

/** `detailed` puts the project above a chat's title and the harness beside it;
 *  `compact` is one line per chat. Sub-agents have one line in both. */
export type ConversationRows = 'detailed' | 'compact'

export const DEFAULT_CONVERSATION_ROWS: ConversationRows = 'detailed'

export function isConversationRows(value: unknown): value is ConversationRows {
  return value === 'detailed' || value === 'compact'
}

/** Whether the Working section is on until somebody turns it on or off. */
export const WORKING_SECTION_AT_FIRST = false

export interface ConversationListView {
  /** Kinds shown, in `CONVERSATION_KINDS` order. */
  kinds: ConversationKind[]
  /** Whether the chats saved schedules made are shown, whatever `kinds` says. */
  schedules: boolean
  grouping: ConversationGrouping
  sort: ConversationSort
  rows: ConversationRows
  /** Chats at work stand in a section of their own, below the others. */
  workingSection: boolean
}

export const DEFAULT_CONVERSATION_LIST_VIEW: ConversationListView = {
  kinds: ['user'],
  schedules: true,
  grouping: DEFAULT_CONVERSATION_GROUPING,
  sort: DEFAULT_CONVERSATION_SORT,
  rows: DEFAULT_CONVERSATION_ROWS,
  workingSection: WORKING_SECTION_AT_FIRST,
}

/** The kinds the Type submenu offers, in menu order. */
export const CONVERSATION_KIND_OPTIONS: readonly {
  value: ConversationKind
  label: string
}[] = [
  { value: 'user', label: 'User' },
  { value: 'automation', label: 'Automation' },
  { value: 'e2e', label: 'E2E' },
]

/** The Type submenu's last tick. */
export const SCHEDULES_LABEL = 'Schedules'

/** The orders the Sort by submenu offers, in menu order. */
export const CONVERSATION_SORT_OPTIONS: readonly {
  value: ConversationSort
  label: string
}[] = [
  { value: 'activity', label: 'Last activity' },
  { value: 'created', label: 'Created' },
  { value: 'title', label: 'Title' },
]

/** The row forms the Rows submenu offers, in menu order. */
export const CONVERSATION_ROWS_OPTIONS: readonly {
  value: ConversationRows
  label: string
}[] = [
  { value: 'detailed', label: 'Detailed' },
  { value: 'compact', label: 'Compact' },
]

/**
 * The mono tag a row wears when the list mixes kinds. A user chat wears
 * none: it is the default, and tagging it would tag almost every row.
 */
export const CONVERSATION_KIND_TAGS: Readonly<
  Partial<Record<ConversationKind, { label: string; title: string }>>
> = {
  automation: { label: 'auto', title: 'Automation run' },
  e2e: { label: 'e2e', title: 'End-to-end suite session' },
}

/** Dedupe and put a kind list in canonical order, dropping unknown values. */
export function normalizeKinds(kinds: Iterable<unknown>): ConversationKind[] {
  const wanted = new Set<unknown>(kinds)
  return CONVERSATION_KINDS.filter((kind) => wanted.has(kind))
}

export function isDefaultConversationListView(
  view: ConversationListView,
  /** The defaults in force (Project grouping when the engine has projects). */
  defaults: ConversationListView = DEFAULT_CONVERSATION_LIST_VIEW,
): boolean {
  return (
    view.grouping === defaults.grouping &&
    view.sort === defaults.sort &&
    view.rows === defaults.rows &&
    view.workingSection === defaults.workingSection &&
    view.schedules === defaults.schedules &&
    view.kinds.length === defaults.kinds.length &&
    view.kinds.every((kind, i) => kind === defaults.kinds[i])
  )
}

export function toggleKind(
  view: ConversationListView,
  kind: ConversationKind,
  checked: boolean,
): ConversationListView {
  const next = new Set(view.kinds)
  if (checked) next.add(kind)
  else next.delete(kind)
  return { ...view, kinds: normalizeKinds(next) }
}

/**
 * Rebuild a view from whatever was persisted. Each field falls back to its
 * default on its own, so a stale or partial record never blanks the list.
 * `legacyGrouping` is the value of the older grouping-only key, honoured
 * only when the record itself has none.
 */
export function parseConversationListView(
  raw: unknown,
  legacyGrouping?: unknown,
): ConversationListView {
  const record =
    typeof raw === 'object' && raw !== null
      ? (raw as Record<string, unknown>)
      : {}
  const grouping = isConversationGrouping(record.grouping)
    ? record.grouping
    : isConversationGrouping(legacyGrouping)
      ? legacyGrouping
      : DEFAULT_CONVERSATION_GROUPING
  const kinds = Array.isArray(record.kinds)
    ? normalizeKinds(record.kinds)
    : [...DEFAULT_CONVERSATION_LIST_VIEW.kinds]
  return {
    kinds,
    // A record from before this setting keeps showing what it showed.
    schedules:
      typeof record.schedules === 'boolean'
        ? record.schedules
        : kinds.includes('user') || kinds.includes('automation'),
    grouping,
    sort: isConversationSort(record.sort)
      ? record.sort
      : DEFAULT_CONVERSATION_SORT,
    rows: isConversationRows(record.rows)
      ? record.rows
      : DEFAULT_CONVERSATION_ROWS,
    workingSection:
      typeof record.workingSection === 'boolean'
        ? record.workingSection
        : WORKING_SECTION_AT_FIRST,
  }
}

export const CONVERSATION_LIST_VIEW_KEY = 'iii-chat-list-view'
/** The grouping-only key this view record replaced; read as a fallback. */
const LEGACY_GROUPING_KEY = 'iii-chat-grouping'

/** The view this browser's chat list has, as it was last saved. */
export function loadConversationListView(): ConversationListView {
  if (typeof window === 'undefined') return DEFAULT_CONVERSATION_LIST_VIEW
  try {
    const raw = window.localStorage.getItem(CONVERSATION_LIST_VIEW_KEY)
    return parseConversationListView(
      raw ? JSON.parse(raw) : undefined,
      window.localStorage.getItem(LEGACY_GROUPING_KEY),
    )
  } catch {
    return DEFAULT_CONVERSATION_LIST_VIEW
  }
}

/** What the Type submenu ticks. */
type ShownTypes = Pick<ConversationListView, 'kinds' | 'schedules'>

const showsAll = ({ kinds, schedules }: ShownTypes): boolean =>
  schedules && kinds.length === CONVERSATION_KINDS.length

/** What the Type row shows: `User`, `User, Schedules`, `All`, or `None`. */
export function typesLabel(view: ShownTypes): string {
  if (showsAll(view)) return 'All'
  const labels = CONVERSATION_KIND_OPTIONS.filter((option) =>
    view.kinds.includes(option.value),
  ).map((option) => option.label)
  if (view.schedules) labels.push(SCHEDULES_LABEL)
  return labels.join(', ') || 'None'
}

/** The trigger tooltip: one line naming every setting. */
export function describeConversationListView(
  view: ConversationListView,
): string {
  const grouping =
    CONVERSATION_GROUPING_OPTIONS.find((o) => o.value === view.grouping)
      ?.label ?? view.grouping
  const sort =
    CONVERSATION_SORT_OPTIONS.find((o) => o.value === view.sort)?.label ??
    view.sort
  const rows =
    CONVERSATION_ROWS_OPTIONS.find((o) => o.value === view.rows)?.label ??
    view.rows
  const working = view.workingSection ? ' · Working section' : ''
  return `${typesLabel(view)} · ${grouping} · ${sort} · ${rows} rows${working}`
}

/**
 * The root a row is listed with. Walks `parentId` through `byId`; a parent
 * that is not loaded ends the walk (the child is then a root of its own, as
 * the tree builder treats it), and a cycle stops at the first repeat.
 */
function rootConversation(
  conversation: Conversation,
  byId: ReadonlyMap<string, Conversation>,
): Conversation {
  const seen = new Set<string>([conversation.id])
  let current = conversation
  for (;;) {
    const parent = current.parentId ? byId.get(current.parentId) : undefined
    if (!parent || seen.has(parent.id)) break
    seen.add(parent.id)
    current = parent
  }
  return current
}

/** The kind a row is listed under: its root's. */
export function effectiveConversationKind(
  conversation: Conversation,
  byId: ReadonlyMap<string, Conversation>,
): ConversationKind {
  const current = rootConversation(conversation, byId)
  if (
    typeof current.sessionMetadata?.side_chat_question === 'string' &&
    current.sessionMetadata.side_chat_keep === true
  )
    return 'user'
  return isConversationKind(current.kind) ? current.kind : 'user'
}

/**
 * The conversations whose root the Type submenu ticks; order preserved. A
 * saved schedule's own chat has a tick of its own, on by default: a person
 * made the schedule, and what it did, or asks, would otherwise stay out of
 * sight among the automations.
 */
export function filterConversationsByType(
  conversations: Conversation[],
  view: ShownTypes,
): Conversation[] {
  if (showsAll(view)) return conversations
  const byId = new Map(conversations.map((c) => [c.id, c]))
  return conversations.filter((c) => {
    const kind = effectiveConversationKind(c, byId)
    return kind === 'automation' &&
      isScheduleChat(rootConversation(c, byId).sessionMetadata)
      ? view.schedules
      : view.kinds.includes(kind)
  })
}

const collator = new Intl.Collator(undefined, {
  sensitivity: 'base',
  numeric: true,
})

export function compareConversations(
  a: Conversation,
  b: Conversation,
  sort: ConversationSort,
): number {
  switch (sort) {
    case 'created':
      return b.createdAt - a.createdAt || b.updatedAt - a.updatedAt
    case 'title':
      return collator.compare(a.title, b.title) || b.updatedAt - a.updatedAt
    default:
      return b.updatedAt - a.updatedAt
  }
}

/**
 * Order root rows. Children are left alone: a sub-agent list is a spawn
 * log, and the tree already keeps it in creation order.
 */
export function sortConversationRoots(
  roots: ConvNode[],
  sort: ConversationSort,
): ConvNode[] {
  return [...roots].sort((a, b) =>
    compareConversations(a.conversation, b.conversation, sort),
  )
}
