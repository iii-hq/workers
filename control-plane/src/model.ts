import type { SessionMeta } from './types.js'

export const ALL_PROJECTS = 'all'

export interface ControlPlaneProject {
  id: string
  name: string
  description: string
  repos?: string[]
  total: number
  done: number
  open_questions: number
  counts: Record<string, number>
}

export interface ControlPlaneTicket {
  id: string
  key: string
  title: string
  status: string
  priority: string
  assignee?: string | null
  labels: string[]
  pills: Array<{ icon: string; text: string }>
  created_at: string
  updated_at: string
  parent_id?: string | null
  project_id?: string | null
  release_id?: string | null
  open_questions: number
}

export interface ControlPlaneRelease {
  id: string
  name: string
  status: 'planned' | 'active' | 'released'
  target_at?: string | null
  released_at?: string | null
  total: number
  done: number
  open_questions: number
  counts: Record<string, number>
  projects: Array<{
    project_id?: string | null
    total: number
    done: number
    open_questions: number
  }>
}

export interface ControlPlaneBoard {
  columns: Array<{
    id: string
    label: string
    tickets: ControlPlaneTicket[]
    total: number
  }>
  doneStatus: string
  canceledStatus?: string | null
  idPrefix: string
}

export interface HarnessStatus {
  session_id: string
  turn_id?: string | null
  status: string
  children: Array<{ session_id: string }>
  /** Whether the session is observing: an active observer will notify it. */
  observing?: boolean
  /**
   * Deprecated alias of `observing`, still emitted by the harness for workers
   * built before the rename. Read through `isObserving`.
   */
  expects_wake?: boolean
  open_asks: number
  /** The session's active observers (omitted when it has none). */
  observers?: ActiveObserver[]
  /**
   * Deprecated alias of `observers`, still emitted by the harness for workers
   * built before the rename. Read through `activeObservers`.
   */
  armed_wakes?: ActiveObserver[]
}

/** One active observer that will notify its session, as `harness::status` lists it. */
export interface ActiveObserver {
  created_at: number
  expires_at?: number | null
}

/** Whether a status says the session is observing, from either harness generation. */
export function isObserving(status: Pick<HarnessStatus, 'observing' | 'expects_wake'>): boolean {
  return Boolean(status.observing ?? status.expects_wake)
}

/** A status's active observers, from either harness generation. */
export function activeObservers(
  status: Pick<HarnessStatus, 'observers' | 'armed_wakes'>,
): ActiveObserver[] | undefined {
  return status.observers ?? status.armed_wakes
}

export interface AskOption {
  label: string
  description?: string
  recommended?: boolean
}

export interface AskQuestion {
  header: string
  question: string
  multi_select?: boolean
  /** None on a worker card's free-text question. */
  options: AskOption[]
  /** `false` on a worker card's question that takes only its options. */
  free_text?: boolean
}

export interface AskAbout {
  ticket?: string
  blocks?: string[]
  class?: AskClass
  why?: string
}

export interface StructuredAnswer {
  header: string
  choice?: string
  choices?: string[]
  other?: string
  skipped?: boolean
}

export interface AskBy {
  channel: string
  user?: string
}

export type AskOutcome =
  | 'answered'
  | 'dismissed'
  | 'withdrawn'
  | 'expired_default'
  | 'not_delivered'

export type AskState =
  | 'open'
  | 'answering'
  | 'answered'
  | 'dismissed'
  | 'withdrawn'
  | 'expired'

export interface AskEntry {
  session_id: string
  question_id: string
  turn_id: string
  asked_by?: string
  /** While open: the sub-agent's parent agent is asked first, not the person. */
  waits_on?: 'agent'
  questions: AskQuestion[]
  about: AskAbout
  asked_at: number
  expires_in_min?: number
  expires_at?: number
  on_expiry: 'block' | { answer: string }
  state: AskState
  answers?: StructuredAnswer[]
  answer_text?: string
  by?: AskBy
  outcome?: AskOutcome
  settled_at?: number
}

export interface KanbanQuestionComment {
  id: string
  ticket_id: string
  parent_id?: string | null
  body: string
  author: string
  created_at: string
  question?: {
    session_id: string
    question_id: string
    questions: AskQuestion[]
    about?: AskAbout | null
    asked_at: number
  }
  answer?: {
    answer_text: string
    by?: AskBy | null
    outcome: AskOutcome
  }
  recorded_by?: string
}

export interface KanbanQuestionView {
  comment: KanbanQuestionComment
  state: AskOutcome | 'open' | 'recorded'
  answer?: KanbanQuestionComment | null
}

export interface ControlPlaneQuestion {
  key: string
  sessionId: string
  questionId: string
  ticketId?: string
  commentId?: string
  questions: AskQuestion[]
  about: AskAbout
  askedAt: number
  state: AskState | AskOutcome | 'recorded'
  answerText?: string
  by?: AskBy | null
  outcome?: AskOutcome
  settledAt?: number
  recordedBy?: string
  harness?: AskEntry
  board?: KanbanQuestionView
}

export interface ControlPlaneProgress {
  releaseId: string | null
  releaseName: string
  done: number
  inProgress: number
  total: number
}

/** The summary writer's check of an item: is the person really needed, for what, and what it recommends. */
export interface AgentCheck {
  waiting: boolean
  text: string
  recommendation: string
  checked_at: string
}

interface NeedBase extends NeedSortValue {
  id: string
  /** The session behind the item; empty for a card no session works on. */
  sessionId: string
  title: string
  card?: ControlPlaneTicket
  agent?: AgentCheck
}

export interface QuestionNeed extends NeedBase {
  kind: 'question'
  questionId: string
  questionClass: AskClass
  question: string
  why?: string
  blocks: string[]
  state: 'open' | 'answering' | 'expired'
  entry: AskEntry
  sessionTitle?: string
  currentTurnId?: string | null
}

export interface StalledNeed extends NeedBase {
  kind: 'stalled'
  lastProgress: number
  observers: HarnessStatus['observers']
}

/** A board card marked as waiting on a person: the "needs you" pill or a configured label. */
export interface CardNeed extends NeedBase {
  kind: 'card'
  marks: string[]
}

/** A chat whose agent ended its turn with a question and got no reply. */
export interface ReplyNeed extends NeedBase {
  kind: 'reply'
  lastMessage: string
}

/** A pending decision the summary writer found that no rule covers. */
export interface FoundNeed extends NeedBase {
  kind: 'found'
}

export type NeedsYouItem = QuestionNeed | StalledNeed | CardNeed | ReplyNeed | FoundNeed

export interface ControlPlaneRun {
  session: Pick<SessionMeta, 'session_id' | 'title' | 'created_at' | 'updated_at'>
  status: HarnessStatus
  card?: ControlPlaneTicket
  subtasks: ControlPlaneTicket[] | null
  progress: ControlPlaneProgress[]
  needsYou: NeedsYouItem[]
  lastProgress: number
  lastAssistant: string
  state: 'working' | 'waiting' | 'stalled' | 'done' | 'failed'
  profile?: string
  startedBy: 'board dispatch' | 'chat' | 'automation'
  descendantSessionIds: string[]
  metrics?: {
    complete: boolean
    totals: {
      sessions: number
      input_tokens: number | null
      output_tokens: number | null
    }
  }
}

export interface ControlPlanePullRequest {
  repo: string
  number: number
  title: string
  url: string
  headRefName: string
  isDraft: boolean
  createdAt: string
  updatedAt: string
  checks: CheckState
  failing: number
  reviewDecision?: string | null
  mergeable?: string | null
  card?: ControlPlaneTicket
  waitReason: string | null
}

export type NeedUrgency = 'now' | 'no-rush'
export type AskClass =
  | 'security'
  | 'publish'
  | 'external_cost'
  | 'data'
  | 'scope'
  | 'run_health'
  | 'routine'

export interface NeedSortValue {
  kind: 'question' | 'stalled' | 'card' | 'reply' | 'found'
  createdAt: number
  blockedCards: number
  questionClass?: AskClass
}

const URGENT_ASK_CLASSES = new Set<AskClass>([
  'run_health',
  'security',
  'publish',
  'external_cost',
  'data',
])

export function needUrgency(item: NeedSortValue): NeedUrgency {
  if (item.kind === 'stalled') return 'now'
  if (item.kind !== 'question') return item.blockedCards > 0 ? 'now' : 'no-rush'
  return item.blockedCards > 0 ||
    URGENT_ASK_CLASSES.has(item.questionClass ?? 'scope')
    ? 'now'
    : 'no-rush'
}

/** Now first, then most blocked cards, then oldest. */
export function sortNeeds<T extends NeedSortValue>(items: readonly T[]): T[] {
  return [...items].sort((a, b) => {
    const urgency =
      Number(needUrgency(b) === 'now') - Number(needUrgency(a) === 'now')
    return (
      urgency || b.blockedCards - a.blockedCards || a.createdAt - b.createdAt
    )
  })
}

export interface StallFacts {
  status: string
  runningChildren: number
  openQuestions: number
  observing: boolean
  observers?: Array<{ expires_at?: number | null }>
  lastProgress: number
}

export function isStalled(
  run: StallFacts,
  now = Date.now(),
  stallAfterMin = 30,
): boolean {
  const observers = run.observers ?? []
  return (
    run.status === 'done' &&
    run.runningChildren === 0 &&
    run.openQuestions === 0 &&
    run.observing &&
    !observers.some((observer) =>
      typeof observer.expires_at === 'number' ? observer.expires_at > now : false,
    ) &&
    now - run.lastProgress >= stallAfterMin * 60_000
  )
}

export interface LinkableCard {
  key: string
  project_id?: string | null
}

function mentionsCard(text: string, key: string): boolean {
  return new RegExp(
    `(^|[^A-Z0-9])${key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}([^A-Z0-9]|$)`,
    'i',
  ).test(text)
}

export function linkedCard<T extends LinkableCard>(
  title: string,
  headBranch: string,
  cards: readonly T[],
): T | undefined {
  return cards.find(
    (card) =>
      mentionsCard(title, card.key) || mentionsCard(headBranch, card.key),
  )
}

export type CheckState = 'passing' | 'failing' | 'running' | 'none'

export interface PrWaitFacts {
  isDraft?: boolean
  checks: CheckState
  reviewDecision?: string | null
  mergeable?: string | null
  mergeStateStatus?: string | null
}

export function prWaitReason(pr: PrWaitFacts): string | null {
  if (pr.isDraft) return 'Draft'
  if (pr.checks === 'failing') return 'CI failing'
  if (pr.reviewDecision === 'REVIEW_REQUIRED') return 'Review requested'
  if (pr.mergeable === 'CONFLICTING' || pr.mergeStateStatus === 'DIRTY') {
    return 'Merge conflict'
  }
  return null
}

export function isInScope(
  scope: string,
  projectId: string | null | undefined,
): boolean {
  return scope === ALL_PROJECTS || projectId === scope
}
