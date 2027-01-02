/**
 * From T3 Code (packages/client-runtime/src/threadRowPreviewThreads.ts at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: the samples are conversations, with what the list knows
 * about one beside it: its pin, an unread finish and its sub-agents at work.
 * There is one machine, no snooze and no branch.
 */
import type { ChatProject } from '@/lib/backend/projects'
import { AWAITING_ANSWER_REASON } from '@/lib/chat-activity'
import type { Conversation } from '@/types/chat'
import type { SidebarProviderEntry } from '../thread-row/SidebarProviderStack'

/** The states a sample chat can be in; each maps to a status the row derives. */
type PreviewStatus =
  | 'working'
  | 'waiting'
  | 'input'
  | 'approval'
  | 'action'
  | 'failed'
  | 'done'
  | 'idle'

interface PreviewSpec {
  readonly title: number
  readonly status: PreviewStatus
  readonly project: 0 | 1
  readonly harness: string
  readonly pullRequest: {
    readonly number: number
    readonly state: 'open' | 'draft' | 'merged' | 'closed'
  } | null
  readonly issues: number
  readonly minutesAgo: number
  /** Sub-agents at work; a chat that waits for them reads as Waiting. */
  readonly subagents?: number
  readonly pinned?: boolean
}

/** A sample chat, and what the list knows about it. */
export interface PreviewChat {
  readonly conversation: Conversation
  readonly pinned: boolean
  readonly finishedUnseen: boolean
  readonly runningSubagentCount: number
}

const TITLES = [
  'Add dynamic workflows to mobile',
  'Quick question about the sidebar',
  'Fix the flaky deploy check',
  'Rename the settings sections',
  'Speed up the build cache',
  'Review the onboarding copy',
  'Upgrade the editor to the new API',
  'Find out why the sidebar jumps when the window is resized in split view',
] as const

/** The samples' harnesses, for a row that looks its logo up. */
export const PREVIEW_HARNESSES: readonly SidebarProviderEntry[] = [
  { id: 'iii', name: 'iii' },
  { id: 'claude-code', name: 'Claude Code' },
  { id: 'acp-codex', name: 'Codex' },
  { id: 'acp-gemini', name: 'Gemini CLI' },
]

/** The samples' projects, for a row that looks its project up. Their icons are
 *  given, so that nothing looks for one in a folder that isn't there. */
export const PREVIEW_PROJECTS: readonly [ChatProject, ChatProject] = [
  {
    id: 'preview-project-shop',
    name: 'acme-shop',
    color: 'blue',
    folders: ['/preview/acme-shop'],
    icon: { kind: 'letters', text: 'AS' },
    created_at_ms: 0,
    updated_at_ms: 0,
  },
  {
    id: 'preview-project-site',
    name: 'website',
    color: 'green',
    folders: ['/preview/website'],
    icon: { kind: 'letters', text: 'WE' },
    created_at_ms: 0,
    updated_at_ms: 0,
  },
]

/** A fixed set covering every status, so the first look at the preview shows each one. */
const EXAMPLES: ReadonlyArray<PreviewSpec> = [
  {
    title: 0,
    status: 'working',
    project: 0,
    harness: 'claude-code',
    pullRequest: { number: 18642, state: 'open' },
    issues: 2,
    minutesAgo: 4,
    pinned: true,
  },
  {
    title: 3,
    status: 'input',
    project: 1,
    harness: 'acp-codex',
    pullRequest: null,
    issues: 0,
    minutesAgo: 12,
  },
  {
    title: 2,
    status: 'done',
    project: 0,
    harness: 'claude-code',
    pullRequest: { number: 18630, state: 'merged' },
    issues: 1,
    minutesAgo: 35,
  },
  {
    title: 6,
    status: 'approval',
    project: 1,
    harness: 'iii',
    pullRequest: { number: 18660, state: 'draft' },
    issues: 0,
    minutesAgo: 50,
  },
  {
    title: 4,
    status: 'waiting',
    project: 0,
    harness: 'acp-gemini',
    pullRequest: null,
    issues: 3,
    minutesAgo: 9,
    subagents: 2,
  },
  {
    title: 7,
    status: 'failed',
    project: 0,
    harness: 'acp-codex',
    pullRequest: { number: 18501, state: 'closed' },
    issues: 0,
    minutesAgo: 300,
  },
  {
    title: 1,
    status: 'idle',
    project: 0,
    harness: 'iii',
    pullRequest: null,
    issues: 0,
    minutesAgo: 2880,
  },
  {
    title: 5,
    status: 'action',
    project: 1,
    harness: 'claude-code',
    pullRequest: null,
    issues: 1,
    minutesAgo: 6,
  },
]

const STATUSES: ReadonlyArray<PreviewStatus> = [
  'working',
  'waiting',
  'input',
  'approval',
  'action',
  'failed',
  'done',
  'idle',
  'idle',
]

// Mulberry32: one seed gives one mix, so a re-render keeps the chats it drew.
export function seededPreviewRandom(seed: number): () => number {
  let state = seed >>> 0
  return () => {
    state = (state + 0x6d2b79f5) >>> 0
    let t = Math.imul(state ^ (state >>> 15), state | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

/** A new mix of sample chats, for checking a layout against chats it was not tuned for. */
function randomSpecs(random: () => number): ReadonlyArray<PreviewSpec> {
  const pick = <T>(values: ReadonlyArray<T>) =>
    values[Math.floor(random() * values.length)] as T
  // Each title once, in a random order. A random sort comparator favors the original order.
  const titles = TITLES.map((_, index) => index)
  for (let index = titles.length - 1; index > 0; index -= 1) {
    const swap = Math.floor(random() * (index + 1))
    const held = titles[index]
    titles[index] = titles[swap]
    titles[swap] = held
  }
  return titles.map((title) => {
    const status = pick(STATUSES)
    const running = !['idle', 'done', 'failed'].includes(status)
    return {
      title,
      status,
      project: random() < 0.6 ? 0 : 1,
      harness: pick(PREVIEW_HARNESSES).id,
      pullRequest:
        random() < 0.5
          ? {
              number: 18000 + Math.floor(random() * 900),
              state: pick(['open', 'open', 'draft', 'merged', 'closed']),
            }
          : null,
      issues: random() < 0.4 ? 1 + Math.floor(random() * 3) : 0,
      // A turn in progress started minutes ago; anything else may be days old.
      minutesAgo: running
        ? 1 + Math.floor(random() * 45)
        : Math.floor(2 + random() * 4000),
      subagents: status === 'waiting' ? 1 + Math.floor(random() * 3) : 0,
      pinned: random() < 0.15,
    }
  })
}

const WAITING_REASON = 'waiting for pending calls'

/** What a session in this state says of itself. */
function stateOf(status: PreviewStatus, since: number): Partial<Conversation> {
  switch (status) {
    case 'working':
      return {
        status: 'working',
        statusSince: { status: 'working', since, reasonSince: since },
      }
    case 'waiting':
      return {
        status: 'working',
        statusReason: WAITING_REASON,
        statusSince: {
          status: 'working',
          since,
          reason: WAITING_REASON,
          reasonSince: since,
        },
      }
    case 'approval':
      return { status: 'working', needsYou: 'approval' }
    case 'action':
      return { status: 'working', needsYou: 'action' }
    case 'input':
      return { status: 'done', statusReason: AWAITING_ANSWER_REASON }
    case 'failed':
      return {
        status: 'error',
        statusReason: 'The build cache could not be restored.',
      }
    case 'done':
    case 'idle':
      return { status: 'done' }
  }
}

/** Linked items as `harness::link` keeps them (`lib/linked-items`). */
function linkedItems(spec: PreviewSpec) {
  const item = (kind: string, page: string, number: number) => ({
    id: `${kind}:github.com/acme/shop#${number}`,
    kind,
    provider: 'github',
    host: 'github.com',
    scope: 'acme/shop',
    key: String(number),
    label: `#${number}`,
    url: `https://github.com/acme/shop/${page}/${number}`,
    title: TITLES[spec.title],
  })
  const { pullRequest } = spec
  return [
    ...(pullRequest
      ? [
          {
            ...item('pull_request', 'pull', pullRequest.number),
            state: { category: pullRequest.state },
          },
        ]
      : []),
    ...Array.from({ length: spec.issues }, (_, issue) => ({
      ...item('issue', 'issues', 41 + issue),
      state: { category: 'open' },
    })),
  ]
}

function previewConversation(
  spec: PreviewSpec,
  index: number,
  now: number,
): Conversation {
  const project = PREVIEW_PROJECTS[spec.project]
  const at = now - spec.minutesAgo * 60_000
  return {
    id: `preview-chat-${index}`,
    title: TITLES[spec.title],
    model: null,
    messages: [],
    started: true,
    harness: spec.harness,
    projectId: project.id,
    workingDir: project.folders[0],
    sessionMetadata: { linked_items: linkedItems(spec) },
    createdAt: at - 30 * 60_000,
    updatedAt: at,
    ...stateOf(spec.status, at),
  }
}

/** Sample chats for the layout editor: the fixed examples, or a random mix when given a seed. */
export function previewConversations(input: {
  readonly now: number
  readonly random: (() => number) | null
}): PreviewChat[] {
  const specs = input.random === null ? EXAMPLES : randomSpecs(input.random)
  return specs.map((spec, index) => ({
    conversation: previewConversation(spec, index, input.now),
    pinned: spec.pinned === true,
    finishedUnseen: spec.status === 'done',
    runningSubagentCount: spec.subagents ?? 0,
  }))
}
