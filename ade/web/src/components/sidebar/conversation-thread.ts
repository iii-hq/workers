/**
 * What a chat looks like to T3 Code's thread row: the one place where a
 * `Conversation` becomes the thread, the project and the providers that
 * `thread-row/SidebarThreadRow` expects.
 */
import type { ReactNode } from 'react'
import { getModelPresentation } from '@/components/chat/model-picker-presentation'
import { type ChatProject, projectOf } from '@/lib/backend/projects'
import { type RowActivity, rowActivity } from '@/lib/chat-row-activity'
import { rowStatus, rowStatusSince } from '@/lib/chat-row-status'
import {
  baseName,
  type ConversationGroup,
  normalizeProjectPath,
} from '@/lib/conversation-groups'
import type { ConversationRows } from '@/lib/conversation-view'
import {
  BUILT_IN_HARNESS,
  conversationHarnessId,
  DEFAULT_HARNESS_ID,
  earlierHarnessIds,
  type HarnessCatalog,
  harnessEntry,
} from '@/lib/harnesses'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  type SidebarRowLayout,
} from '@/lib/sidebar-row-layout'
import type { Conversation, ModelOption } from '@/types/chat'
import type { SidebarProviderEntry } from './thread-row/SidebarProviderStack'
import { sidebarRowContent } from './thread-row/sidebarRowContent'
import {
  cardLayout,
  draftCardHeight,
  namesHarness,
  namesModel,
  resolveSidebarRowShape,
  type SidebarThreadRowVariant,
} from './thread-row/sidebarRowLines'
import type { SidebarThreadSummary } from './thread-row/threadStatus'
import type { SidebarRowProject } from './thread-row/types'

const iso = (ms: number) => new Date(ms).toISOString()
const isoOrNull = (ms: number | undefined) =>
  ms === undefined ? null : iso(ms)

type Runtime = NonNullable<SidebarThreadSummary['runtime']>

/** The run a row reads its status from, for each thing a chat can be doing. */
function runOf(
  activity: RowActivity,
  conversation: Conversation,
  failureSeen: boolean,
): Pick<
  SidebarThreadSummary,
  'runtime' | 'latestRun' | 'lastVisitedAt' | 'blockedOnThreadWait'
> {
  const since = isoOrNull(rowStatusSince(activity, conversation))
  const runtime = (status: Runtime['status']): Runtime => ({
    status,
    providerInstanceId: conversationHarnessId(conversation),
    activityStartedAt: null,
    lastError: null,
    lastErrorClass: null,
  })
  const rest = {
    runtime: null,
    latestRun: null,
    lastVisitedAt: null,
    blockedOnThreadWait: false,
  }
  switch (activity) {
    case 'thinking':
    case 'functions':
    case 'preparing':
    case 'compacting':
    case 'stopping':
      return {
        ...rest,
        runtime: { ...runtime('running'), activityStartedAt: since },
      }
    // Its turn is open but parked, and a wait counts from where the work ended.
    case 'pending':
      return {
        ...rest,
        runtime: runtime('running'),
        blockedOnThreadWait: true,
        latestRun: { status: 'running', completedAt: since },
      }
    case 'observer':
      return {
        ...rest,
        runtime: runtime('idle'),
        latestRun: { status: 'completed', completedAt: since },
      }
    // It stays until the chat goes on: opening it doesn't give the plan back.
    case 'limited':
      return {
        ...rest,
        runtime: {
          ...runtime('failed'),
          lastError: conversation.statusReason ?? 'Error',
          lastErrorClass: 'usage_limit',
          limitResetsAt: isoOrNull(conversation.statusFailure?.resetsAtMs),
        },
      }
    case 'error':
      return {
        ...rest,
        runtime: {
          ...runtime('failed'),
          lastError: conversation.statusReason ?? 'Error',
        },
        latestRun: {
          status: 'failed',
          completedAt: iso(conversation.updatedAt),
        },
        // Looked at since it failed, or never: as for a finish, below.
        lastVisitedAt: iso(failureSeen ? conversation.updatedAt : 0),
      }
    // Read or not is the list's own mark, not a visit's time: never visited.
    case 'finished':
      return {
        ...rest,
        latestRun: {
          status: 'completed',
          completedAt: iso(conversation.updatedAt),
        },
        lastVisitedAt: iso(0),
      }
    default:
      return rest
  }
}

export function conversationThread(
  conversation: Conversation,
  options: {
    depth?: number
    finishedUnseen?: boolean
    failureSeen?: boolean
    runningSubagentCount?: number
  } = {},
): SidebarThreadSummary {
  const activity = rowActivity(conversation, options)
  return {
    id: conversation.id,
    title: conversation.title,
    providerInstanceHistory: earlierHarnessIds(conversation),
    modelSelection: {
      instanceId: conversationHarnessId(conversation),
      model: conversation.model,
    },
    updatedAt: iso(conversation.updatedAt),
    hasPendingApprovals: activity === 'approval',
    hasPendingUserInput: activity === 'question',
    hasPendingUserAction: activity === 'action',
    runningSubagentCount: options.runningSubagentCount ?? 0,
    ...runOf(activity, conversation, options.failureSeen ?? false),
  }
}

/** How many sub-agents are at work under each chat, however deep; one that
 *  waits, or needs the reader, says that on its own row. */
export function runningSubagentCounts(
  conversations: readonly Conversation[],
): ReadonlyMap<string, number> {
  const byId = new Map(conversations.map((c) => [c.id, c]))
  const counts = new Map<string, number>()
  for (const conversation of conversations) {
    if (rowStatus(rowActivity(conversation)) !== 'working') continue
    const seen = new Set([conversation.id])
    let parent = conversation.parentId
    while (parent && !seen.has(parent)) {
      seen.add(parent)
      counts.set(parent, (counts.get(parent) ?? 0) + 1)
      parent = byId.get(parent)?.parentId
    }
  }
  return counts
}

const NO_PROVIDERS: ReadonlyMap<string, SidebarProviderEntry> = new Map()

/** The harnesses these chats run on, or ran on before. */
export function usedHarnessIds(
  conversations: readonly Conversation[],
): string[] {
  const ids = new Set<string>()
  for (const conversation of conversations) {
    ids.add(conversationHarnessId(conversation))
    for (const id of earlierHarnessIds(conversation)) ids.add(id)
  }
  return [...ids].sort()
}

/**
 * The harnesses the rows can draw. None where iii runs every chat: its mark on
 * each row would tell nothing apart.
 */
export function sidebarProviderEntries(
  catalog: HarnessCatalog | undefined,
  used: readonly string[],
): ReadonlyMap<string, SidebarProviderEntry> {
  if (!catalog || used.every((id) => id === DEFAULT_HARNESS_ID))
    return NO_PROVIDERS
  return new Map(used.map((id) => [id, harnessEntry(catalog, id)]))
}

/** The badges of what a chat is linked to; each absent without any. */
export interface ConversationBadges {
  pullRequests?: ReactNode
  issues?: ReactNode
  /** The pull requests by name, for the foot of the hover card. */
  pullRequestList?: ReactNode
  /** The badges in words, for the row's description. The checks aren't in it:
   *  they change by themselves, and the badge's own name has them. */
  label?: string
}

/** What the list knows about all its rows. */
export interface ConversationRowContext {
  rows: ConversationRows
  layout: SidebarRowLayout
  /** The engine's chat projects; absent on an engine without them. */
  projects?: readonly ChatProject[]
  /** Where a chat started without a folder runs: no folder of its own. */
  defaultFolder?: string | null
  providers: ReadonlyMap<string, SidebarProviderEntry>
  /** Keep it the same function while it answers the same. */
  badgesOf?: (conversation: Conversation) => ConversationBadges | undefined
  /** The model catalog, for the names of the models. */
  models?: readonly ModelOption[]
  touch: boolean
}

/** One chat's row, but for the chat itself: `ConversationRow` draws it. */
export interface ConversationRowView {
  variant: SidebarThreadRowVariant
  layout: SidebarRowLayout
  project: SidebarRowProject | null
  /** The section's header already names the project. */
  underProject: boolean
  providers: ReadonlyMap<string, SidebarProviderEntry>
  /** What the row names in place of a project, the harness or the model, for
   *  its description. */
  harnessName?: string
  /** Its group, when the heading above the row does not name it. */
  groupName?: string
  runningSubagentCount: number
  badges?: ConversationBadges
  /** The chat's model by the name the catalog gives it. */
  modelLabel?: string | null
  touch: boolean
}

export const COMPACT_ROW_VIEW: ConversationRowView = {
  variant: 'folder',
  layout: DEFAULT_SIDEBAR_ROW_LAYOUT,
  project: null,
  underProject: false,
  providers: NO_PROVIDERS,
  runningSubagentCount: 0,
  touch: false,
}

/** Where a chat belongs: its chat project, else a folder of its own. */
export function rowProject(
  conversation: Conversation,
  {
    projects,
    defaultFolder,
  }: Pick<ConversationRowContext, 'projects' | 'defaultFolder'>,
): SidebarRowProject | null {
  const project =
    projects?.find((p) => p.id === conversation.projectId) ??
    // A chat that was never sent has no project yet, but maybe one's folder.
    (conversation.draft && !conversation.projectId
      ? projectOf(conversation.workingDir, projects ?? [])
      : null)
  const path = normalizeProjectPath(conversation.workingDir)
  if (project)
    return {
      name: project.name,
      color: project.color,
      path: path ?? undefined,
      chatProject: project,
    }
  if (!path || path === normalizeProjectPath(defaultFolder)) return null
  return { name: baseName(path), path }
}

/** Where a chat stands in the list. */
export interface ConversationRowPlace {
  group: Pick<ConversationGroup, 'archived' | 'shelf' | 'chatGroup'>
  underProject: boolean
  depth: number
  runningSubagentCount: number
}

/** What the chat has to show on its row, but for what every chat has. */
const rowContent = (
  conversation: Conversation,
  view: Pick<
    ConversationRowView,
    'project' | 'underProject' | 'providers' | 'runningSubagentCount' | 'badges'
  >,
) =>
  sidebarRowContent({
    thread: conversationThread(conversation, {
      runningSubagentCount: view.runningSubagentCount,
    }),
    project: view.project,
    underProject: view.underProject,
    providerEntryByInstanceId: view.providers,
    pullRequestBadge: view.badges?.pullRequests,
    issueBadge: view.badges?.issues,
  })

/** For a chat that has not even a model to name. */
const harnessNameOf = (
  conversation: Conversation,
  providers: ReadonlyMap<string, SidebarProviderEntry>,
) =>
  providers.get(conversationHarnessId(conversation))?.name ??
  BUILT_IN_HARNESS.name

const labelOfModel = (
  { model }: Conversation,
  { models }: Pick<ConversationRowContext, 'models'>,
) => (model ? getModelPresentation(model, models ?? []).label : null)

export function conversationRowView(
  conversation: Conversation,
  place: ConversationRowPlace,
  context: ConversationRowContext,
): ConversationRowView {
  const { underProject, runningSubagentCount } = place
  const { providers } = context
  const project = rowProject(conversation, context)
  // Compact, every sub-agent and what is filed away is one line whatever the
  // layout says. Every other chat is a card, so that its title never shares a
  // line with its status.
  const filed =
    place.group.archived ||
    place.group.shelf === 'snoozed' ||
    place.group.shelf === 'settled'
  const variant =
    context.rows === 'compact' || place.depth > 0 || (filed && underProject)
      ? 'folder'
      : filed
        ? 'slim'
        : 'card'
  const badges = context.badgesOf?.(conversation)
  const content = rowContent(conversation, {
    project,
    underProject,
    providers,
    runningSubagentCount,
    badges,
  })
  const layout =
    variant === 'card' ? cardLayout(context.layout, content) : context.layout
  const modelLabel = labelOfModel(conversation, context)
  return {
    variant,
    layout,
    project,
    underProject,
    providers,
    harnessName: layout.top.some(namesHarness)
      ? providers.get(conversationHarnessId(conversation))?.name
      : layout.top.some(namesModel)
        ? (modelLabel ?? harnessNameOf(conversation, providers))
        : undefined,
    groupName:
      conversation.chatGroup &&
      conversation.chatGroup.id !== place.group.chatGroup?.id
        ? conversation.chatGroup.name
        : undefined,
    runningSubagentCount,
    badges,
    modelLabel,
    touch: context.touch,
  }
}

/** How a chat that was never sent stands in the list. */
export interface DraftRowView {
  project: SidebarRowProject | null
  /** Named in place of a project. */
  harness?: SidebarProviderEntry
  /** Named where it has neither. */
  modelLabel: string
  /** One line instead of a card. */
  compact: boolean
  height: number
}

export function draftRowView(
  conversation: Conversation,
  context: ConversationRowContext,
): DraftRowView {
  const { layout, providers, touch } = context
  const project = rowProject(conversation, context)
  const content = rowContent(conversation, {
    project,
    underProject: false,
    providers,
    runningSubagentCount: 0,
  })
  const harness =
    !project &&
    (cardLayout(layout, content).top.some(namesHarness) ||
      layout.top.some(({ id }) => id === 'agents'))
      ? providers.get(conversationHarnessId(conversation))
      : undefined
  const compact = context.rows === 'compact'
  return {
    project,
    harness,
    modelLabel:
      labelOfModel(conversation, context) ??
      harnessNameOf(conversation, providers),
    compact,
    height: draftCardHeight(layout, { compact, touch }),
  }
}

/**
 * `conversationRowView`, the same object as long as nothing in it changed: a
 * list that is worked out again leaves the rows of the other chats alone.
 */
export function conversationRowViews(context: ConversationRowContext) {
  const known = new WeakMap<
    Conversation,
    { place: string; view: ConversationRowView }
  >()
  return (
    conversation: Conversation,
    place: ConversationRowPlace,
  ): ConversationRowView => {
    const at = [
      place.group.archived,
      place.group.shelf,
      place.group.chatGroup?.id,
      place.underProject,
      place.depth > 0,
      place.runningSubagentCount,
    ].join()
    const held = known.get(conversation)
    if (held?.place === at) return held.view
    const view = conversationRowView(conversation, place, context)
    known.set(conversation, { place: at, view })
    return view
  }
}

/** How tall `ConversationRow` draws the chat, at the 16px root size. */
export function conversationRowHeight(
  conversation: Conversation,
  view: ConversationRowView,
): number {
  return resolveSidebarRowShape({
    variant: view.variant,
    layout: view.layout,
    touch: view.touch,
    content: rowContent(conversation, view),
  }).height
}
