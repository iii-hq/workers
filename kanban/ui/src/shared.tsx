import { type ExtensionIii, type SentFrom, ShadcnBadge, StatusDot } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import * as lucide from '@iii-workers/icons'
import { type LucideIcon, Tag } from '@iii-workers/icons'
import { useSyncExternalStore } from 'react'
import { type StatusStep, statusStep } from './board-state'
import type { Question, QuestionAnswer, QuestionAnswerResult, StructuredAnswer } from './question-rules'
import { ColumnStatusIcon, PriorityIcon, priorityRank } from './ui/glyphs'
import { PriorityMenu, StatusMenu } from './ui/properties'
import { humanize } from './ui/tone'

export type Column = { id: string; label: string }

/** A badge another worker pins on a ticket: a lucide icon name and a short text. */
export type Pill = { icon: string; text: string }

export type TicketSummary = {
  id: string
  key: string
  title: string
  status: string
  priority: string
  assignee: string | null
  /** On a team board, the person whose agent the assignee is. */
  assignee_owner?: string | null
  labels: string[]
  pills: Pill[]
  order: number
  created_at: string
  updated_at: string
  deleted_at: string | null
  comment_count: number
  open_questions: number
  parent_id: string | null
  project_id: string | null
  release_id: string | null
}

export type BoardColumn = { id: string; label: string; tickets: TicketSummary[] }

export type BoardData = {
  columns: BoardColumn[]
  ticket_count: number
  deleted_count: number
  priorities: string[]
  default_status: string
  id_prefix: string
  data_path_resolved: string
  board_file: string
  updated_at: string
  /** The column that counts as done for progress, releases and subtasks. */
  done_status: string
  /** The column that counts as canceled: out of progress and release totals. Null when the board has none. */
  canceled_status: string | null
  projects: ProjectView[]
  releases: ReleaseView[]
}

export type GlyphTone = 'blue' | 'purple' | 'teal' | 'green' | 'amber' | 'rose'

export type Project = {
  id: string
  name: string
  description: string
  lead: string | null
  color: GlyphTone | null
  repos?: string[]
  source_label: string | null
  created_at: string
  updated_at: string
  archived_at: string | null
}

export type Release = {
  id: string
  name: string
  description: string
  /** `YYYY-MM-DD`. */
  target_at: string | null
  released_at: string | null
  source_label: string | null
  created_at: string
  updated_at: string
}

/** Live tickets per column id. */
export type ColumnCounts = Record<string, number>

export type ProjectView = Project & {
  status: 'active' | 'archived'
  /** Its id on the team board, once it went there. */
  moved_to?: string | null
  total: number
  done: number
  counts: ColumnCounts
}

export type ReleaseView = Release & {
  status: 'planned' | 'active' | 'released'
  total: number
  done: number
  counts: ColumnCounts
  /** Not-done tickets in a released release. */
  reopened: number
  projects: { project_id: string | null; total: number; done: number }[]
}

export type Brief = {
  id: string
  key: string
  title: string
  status: string
  priority: string
  assignee: string | null
  assignee_owner?: string | null
  deleted_at: string | null
  project_id: string | null
  release_id: string | null
}

export type ConvertResult = {
  entity: ProjectView | ReleaseView | null
  created: boolean
  /** Ticket keys per outcome. */
  buckets: { added: string[]; already_here: string[]; in_other: string[]; deleted: string[] }
  tickets: TicketSummary[]
}

export type Change = { field: string; from: unknown; to: unknown }

export type Comment = {
  id: string
  ticket_id: string
  parent_id: string | null
  body: string
  author: string
  /** On a team board, the person whose agent `author` is; `user` for your own. */
  owner?: string | null
  created_at: string
  question?: Question
  answer?: QuestionAnswer
  recorded_by?: string
}

export type Activity = {
  id: string
  ticket_id: string
  seq: number
  type: string
  actor: string
  /** Whose agent `actor` is, as on a comment. */
  owner?: string | null
  at: string
  changes?: Change[]
  comment_id?: string | null
}

/** Who is working on a ticket now ('kanban::ticket::claim'). */
export type Claim = { by: string; owner?: string | null; status: string; at: string }

/** This machine's board, or its team's. */
export type Which = 'local' | 'team'

export type Ticket = {
  /** Set on a ticket of the team board. */
  board?: Which
  claim?: Claim | null
  assignee_owner?: string | null
  id: string
  key: string
  title: string
  description: string
  status: string
  priority: string
  assignee: string | null
  labels: string[]
  pills?: Pill[]
  order: number
  created_at: string
  updated_at: string
  deleted_at: string | null
  created_by: string
  comments: Comment[]
  open_questions: number
  activity: Activity[]
  parent_id: string | null
  project_id: string | null
  release_id: string | null
  /** Every ticket the worker returns (and every change event) carries these. */
  parent: Brief | null
  children: Brief[]
  progress: { done: number; total: number }
}

/** Who a ticket can go to: an agent profile and, on a team board, a person. */
export type AgentProfile = {
  id: string
  name: string
  person?: boolean
  /** Left the team: old tickets still show the name, and nothing new goes to them. */
  gone?: boolean
  description: string | null
  logo: string | null
  icon: string | null
  color: string | null
  model: string | null
}

/** 'kanban::ticket::links': tickets this one mentions by key, and tickets whose text mentions it. */
export type TicketLinks = { mentions: TicketSummary[]; mentioned_by: TicketSummary[] }

/** The team board of this machine, on another engine. */
export type RemoteInfo = {
  /** How this machine's identity worker names the server. */
  server: string
  host: string
  /** Your name there, once it said so; on this machine you are `user`. */
  user: string | null
  /** You may invite and remove others. */
  admin: boolean
  connected: boolean
  /** Why it is not connected, once that is known, and what kind of reason. */
  error: string | null
  code: string | null
}

export type Person = {
  /** What a ticket's `assignee` is for them: `user` for you. */
  id: string
  name: string
  display_name: string
  you: boolean
  /** The board is on their machine. */
  host: boolean
  admin: boolean
  connected: boolean
  machines: number
  active: boolean
}

/** `anyone`: a link that lets in whoever has it; its `name` is empty. Absent from a team on an older worker. */
export type Invite = {
  id: string
  name: string
  anyone?: boolean
  used?: number
  admin: boolean
  expires_at: string
}

/** What `kanban::member::invite` made: `invite` to paste, `link` to click. An older worker makes no link. */
export type MadeInvite = { name: string; invite: string; link?: string | null; existing: boolean }

/** 'kanban::member::list': who works on a board. `team` false: only you. */
export type People = {
  team: boolean
  people: Person[]
  admin: boolean
  url: string | null
  /** Where the team knows accounts: the link for whoever has one. No secret in it. */
  team_link?: string | null
  invites: Invite[]
}

export type NoticeKind = 'assigned' | 'question' | 'mention' | 'reply' | 'comment'

export type InboxNotice = {
  id: string
  kind: NoticeKind
  ticket_id: string
  ticket_key: string
  ticket_title: string
  text: string
  by: string
  owner?: string | null
  comment_id?: string | null
  at: string
  read: boolean
  board?: Which
}

/** 'kanban::inbox::list'. `team_error`: why the team's are missing. */
export type Inbox = { notices: InboxNotice[]; unread: number; team_error?: string }

export type Shared = {
  project_id: string | null
  tickets: { from: string; to: string | null; title: string }[]
  detached: string[]
  /** The ones, moved or not, that come after a ticket which will be on the other board. */
  untied: string[]
}

export type Backup = { name: string; bytes: number; at: string; daily: boolean }

export type ConfigInfo = {
  configuration_id: string
  data_path: string
  data_path_resolved: string
  board_file: string
  project_root: string
  id_prefix: string
  default_status: string
  done_status: string
  canceled_status: string | null
  columns: Column[]
  priorities: string[]
  agents_path_resolved: string
  /** How many observers `kanban::on-change` and `kanban::on-comment` have. */
  observers: { change: number; comment: number }
  /** Null for the local board. Absent from a worker older than team boards. */
  remote?: RemoteInfo | null
}

export type ChangeEvent = {
  event: string
  /** Set on a change of the team board. */
  board?: Which
  ticket_id?: string
  ticket_key?: string
  /** Absent on `config.updated`: the columns or statuses changed, read again. */
  ticket?: Ticket | null
  comment?: Comment | null
  at: string
}

/** Called after every ticket write, and with `config.updated` after a configuration reload. */
export const CHANGE_FN = 'kanban::on-change'
/** Called once per comment created. */
export const COMMENT_FN = 'kanban::on-comment'
/** Called for each change that asks for your attention. */
export const NOTICE_FN = 'kanban::on-notice'

/** The 'kanban::on-change' event that names no ticket: the configuration was reloaded. */
export const CONFIG_EVENT = 'config.updated'

export const COLUMNS_CONFIGURATION_ID = 'kanban'
export const BOARD_PAGE_ID = 'kanban-board'
export const TICKET_PAGE_ID = 'kanban-ticket'
export const RELEASES_PAGE_ID = 'kanban-releases'
export const PROJECTS_PAGE_ID = 'kanban-projects'

/**
 * Project and release writes call no 'kanban::on-change'. Pages that make one dispatch this window event
 * (same tab) so open boards and pickers read the plan again; other tabs catch up on their next read.
 */
export const PLAN_CHANGED_EVENT = 'kanban:plan-changed'

export function announcePlanChange(): void {
  window.dispatchEvent(new CustomEvent(PLAN_CHANGED_EVENT))
}

/* ── the two boards ───────────────────────────────────────────────────── */

/** The connections made by `onBoard`, and which board each is for. */
const boards = new WeakMap<ExtensionIii, Which>()

/** The lists that answer for both boards unless told which one. */
const BOTH = new Set(['kanban::project::list', 'kanban::release::list'])

/**
 * The same connection, for one board: what goes through it to a kanban function is about that board, and only its
 * changes come back (`subscribeChanges`). Agent profiles, sessions, backups and the inbox are of this machine on either
 * board. On
 * the local one a ticket is still found by its key, wherever it is now.
 */
export function onBoard(iii: ExtensionIii, which: Which): ExtensionIii {
  const mark = (id: string) =>
    which === 'team'
      ? /^kanban::/.test(id) && !/^kanban::(agent|sessions|inbox|team|backup)::|^kanban::board::rekey$/.test(id)
      : BOTH.has(id) || id.startsWith('kanban::member::')
  const call: ExtensionIii['call'] = (id, payload, options) =>
    iii.call(id, mark(id) ? { ...payload, board: which } : payload, options)
  const scoped: ExtensionIii = {
    browserId: iii.browserId,
    call,
    trigger: call,
    on: (...args) => iii.on(...args),
    observe: (...args) => iii.observe(...args),
    addConnectionStateListener: (handler) => iii.addConnectionStateListener(handler),
  }
  boards.set(scoped, which)
  return scoped
}

/** Whether an event is of the board this connection is for (any, for one that is for none). */
function concerns(iii: ExtensionIii, event: ChangeEvent): boolean {
  const which = boards.get(iii)
  return !which || event?.event === CONFIG_EVENT || (event?.board === 'team') === (which === 'team')
}

/** What a person is called. A name made of one lowercase word reads as an agent's does. */
export const personName = (person: Pick<Person, 'name' | 'display_name'>): string =>
  person.display_name === person.name ? humanize(person.name) : person.display_name

/** The people of a team board, as profiles a ticket can go to. */
function asProfiles(team: People | null): AgentProfile[] {
  if (!team?.team) return []
  return team.people.map((person) => ({
    id: person.id,
    name: person.you ? 'You' : personName(person),
    person: true,
    gone: !person.active,
    description: null,
    logo: null,
    icon: null,
    color: null,
    model: null,
  }))
}

export const api = {
  board: (iii: ExtensionIii) => iii.call<BoardData>('kanban::board::get', {}),
  config: (iii: ExtensionIii) => iii.call<ConfigInfo>('kanban::config::info', {}),
  /** The agent profiles of this machine and, on a team board, its people first. */
  agents: async (iii: ExtensionIii) => {
    const [profiles, team] = await Promise.all([
      iii
        .call<{ agents: AgentProfile[]; source: string; error?: string }>('kanban::agent::list', {})
        .catch(() => ({ agents: [] as AgentProfile[] })),
      api.people(iii).catch(() => null),
    ])
    return { ...profiles, agents: [...asProfiles(team), ...(profiles.agents ?? [])] }
  },
  people: (iii: ExtensionIii) => iii.call<People>('kanban::member::list', {}),
  /** Without a name: for anybody who has it. */
  invite: (iii: ExtensionIii, payload: { name?: string; admin?: boolean }) =>
    iii.call<MadeInvite>('kanban::member::invite', payload),
  /** A member, or an open invite by its id. */
  removeMember: (iii: ExtensionIii, who: string) => iii.call<People>('kanban::member::remove', { who }),
  setupTeam: (iii: ExtensionIii, payload: { name?: string; url?: string; prefix?: string }) =>
    iii.call<{ host: string; prefix: string; rekeyed: number }>('kanban::team::setup', payload),
  joinTeam: (iii: ExtensionIii, payload: { invite: string; name?: string; switch?: boolean } | { server: string }) =>
    iii.call<RemoteInfo>('kanban::team::join', payload, { timeoutMs: 90_000 }),
  leaveTeam: (iii: ExtensionIii) => iii.call<{ left: boolean }>('kanban::team::leave', {}),
  /** The teams this machine is on, whatever they share. Empty without an identity worker. */
  servers: (iii: ExtensionIii) =>
    iii
      .call<{ servers: { server: string; host?: string; name?: string }[] }>('identity::servers::list', {})
      .then((answer) => answer.servers ?? [])
      .catch(() => []),
  /** What to offer as the person's name on a team: this computer's user. */
  suggestedName: (iii: ExtensionIii) =>
    iii
      .call<{ suggested_name?: string | null }>('identity::servers::list', {})
      .then((answer) => answer.suggested_name ?? '')
      .catch(() => ''),
  /** Whether this engine is a team's, whatever it shares with it. */
  hasTeam: (iii: ExtensionIii) =>
    iii
      .call<{ team: boolean }>('identity::team::get', {})
      .then((answer) => Boolean(answer.team))
      .catch(() => false),
  rekey: (iii: ExtensionIii, prefix: string) =>
    iii.call<{ prefix: string; rekeyed: number }>('kanban::board::rekey', { prefix }),
  share: (iii: ExtensionIii, payload: { project?: string; tickets?: string[]; dry_run?: boolean }) =>
    iii.call<Shared>('kanban::team::share', payload, { timeoutMs: 120_000 }),
  inbox: (iii: ExtensionIii) => iii.call<Inbox>('kanban::inbox::list', { limit: 50 }),
  inboxRead: (iii: ExtensionIii, payload: { ids: string[] } | { up_to: string }) =>
    iii.call<{ unread: number }>('kanban::inbox::read', payload),
  backups: (iii: ExtensionIii) =>
    iii.call<{ backups: Backup[]; folder: string; keep_days: number }>('kanban::backup::list', {}),
  backUp: (iii: ExtensionIii) => iii.call<Backup>('kanban::backup::create', {}),
  restoreBackup: (iii: ExtensionIii, name: string) =>
    iii.call<{ name: string; tickets: number; before: string | null }>('kanban::backup::restore', { name }),
  ticket: (iii: ExtensionIii, id: string) => iii.call<Ticket>('kanban::ticket::get', { id }),
  create: (iii: ExtensionIii, payload: Record<string, unknown>) => iii.call<Ticket>('kanban::ticket::create', payload),
  update: (iii: ExtensionIii, payload: Record<string, unknown>) => iii.call<Ticket>('kanban::ticket::update', payload),
  move: (iii: ExtensionIii, payload: Record<string, unknown>) => iii.call<Ticket>('kanban::ticket::move', payload),
  remove: (iii: ExtensionIii, payload: Record<string, unknown>) => iii.call<Ticket>('kanban::ticket::delete', payload),
  restore: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<Ticket>('kanban::ticket::restore', payload),
  comment: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<{ comment: Comment; ticket: Ticket }>('kanban::comment::create', payload),
  answerQuestion: (
    iii: ExtensionIii,
    payload: { ticket_id: string; comment_id: string; user: string; from?: SentFrom } & (
      | { answers: StructuredAnswer[] }
      | { dismissed: true }
    ),
  ) => iii.call<QuestionAnswerResult>('kanban::question::answer', payload),
  links: (iii: ExtensionIii, id: string) => iii.call<TicketLinks>('kanban::ticket::links', { id }),
  projects: (iii: ExtensionIii, includeArchived = true) =>
    iii.call<{ projects: ProjectView[] }>('kanban::project::list', { include_archived: includeArchived }),
  createProject: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<ProjectView>('kanban::project::create', payload),
  updateProject: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<ProjectView>('kanban::project::update', payload),
  archiveProject: (iii: ExtensionIii, id: string) => iii.call<ProjectView>('kanban::project::archive', { id }),
  restoreProject: (iii: ExtensionIii, id: string) => iii.call<ProjectView>('kanban::project::restore', { id }),
  releases: (iii: ExtensionIii) => iii.call<{ releases: ReleaseView[] }>('kanban::release::list', {}),
  createRelease: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<ReleaseView>('kanban::release::create', payload),
  updateRelease: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<ReleaseView>('kanban::release::update', payload),
  /** `move_open_to`: a release id, `null` to take not-done tickets out of any release; required when some aren't done. */
  shipRelease: (iii: ExtensionIii, payload: { id: string; move_open_to?: string | null }) =>
    iii.call<{ release: ReleaseView; moved: TicketSummary[] }>('kanban::release::ship', payload),
  reopenRelease: (iii: ExtensionIii, id: string) => iii.call<ReleaseView>('kanban::release::reopen', { id }),
  deleteRelease: (iii: ExtensionIii, id: string) => iii.call<{ deleted: boolean }>('kanban::release::delete', { id }),
  convertLabel: (iii: ExtensionIii, payload: Record<string, unknown>) =>
    iii.call<ConvertResult>('kanban::label::convert', payload),
}

type Listener = (event: ChangeEvent) => void

const hubListeners = new Set<Listener>()
let hubTeardown: (() => void) | null = null

function hubInit(iii: ExtensionIii): void {
  const handlerId = 'iii::kanban-ui::events'
  const offHandler = iii.on<ChangeEvent>(handlerId, (payload) => {
    for (const listener of [...hubListeners]) {
      try {
        listener(payload)
      } catch {
        undefined
      }
    }
  })
  const offObserver = iii.observe(CHANGE_FN, `${handlerId}::${iii.browserId}`)
  hubTeardown = () => {
    offObserver()
    offHandler()
  }
}

export function subscribeChanges(iii: ExtensionIii, listener: Listener): () => void {
  const heard: Listener = (event) => {
    if (concerns(iii, event)) listener(event)
  }
  hubListeners.add(heard)
  if (hubListeners.size === 1) hubInit(iii)
  return () => {
    hubListeners.delete(heard)
    if (hubListeners.size === 0 && hubTeardown) {
      hubTeardown()
      hubTeardown = null
    }
  }
}

/** What went wrong, for a person: without the code in front that is there for programs. */
export const plainError = (error: unknown): string => sentence(errorMessage(error).replace(/^[A-Z][A-Z_]+: /, ''))

export const sentence = (text: string): string => text.charAt(0).toUpperCase() + text.slice(1)

export const hasCode = (error: unknown, code: string): boolean =>
  (error as { code?: unknown } | null)?.code === code || errorMessage(error).startsWith(`${code}:`)

/* ── own writes ───────────────────────────────────────────────────────── */

const ownWrites = new Map<string, string>()
const ownListeners = new Set<() => void>()
let ownVersion = 0

/**
 * The newest `updated_at` this browser tab got back from a write of its own,
 * per ticket id. A ticket that has not changed since is the user's own edit,
 * so it never counts as "changed since your last visit"; a later edit by an
 * agent does.
 */
export const OWN_WRITES: ReadonlyMap<string, string> = ownWrites

/** Record a write this tab made (the ticket as the server returned it). */
export function noteOwnWrite(ticket: { id: string; updated_at: string }): void {
  const known = ownWrites.get(ticket.id)
  if (known !== undefined && Date.parse(known) >= Date.parse(ticket.updated_at)) return
  ownWrites.set(ticket.id, ticket.updated_at)
  ownVersion += 1
  for (const listener of ownListeners) listener()
}

/** Re-render when an own write is recorded; the value only changes to say so. */
export function useOwnWritesVersion(): number {
  return useSyncExternalStore(
    (listener) => {
      ownListeners.add(listener)
      return () => ownListeners.delete(listener)
    },
    () => ownVersion,
  )
}

export function summarizeTicket(ticket: Ticket): TicketSummary {
  return {
    id: ticket.id,
    key: ticket.key,
    title: ticket.title,
    status: ticket.status,
    priority: ticket.priority,
    assignee: ticket.assignee,
    assignee_owner: ticket.assignee_owner ?? null,
    labels: ticket.labels ?? [],
    pills: ticket.pills ?? [],
    order: ticket.order,
    created_at: ticket.created_at,
    updated_at: ticket.updated_at,
    deleted_at: ticket.deleted_at,
    comment_count: ticket.comments?.length ?? 0,
    open_questions: ticket.open_questions,
    parent_id: ticket.parent_id ?? null,
    project_id: ticket.project_id ?? null,
    release_id: ticket.release_id ?? null,
  }
}

export function statusLabel(columns: Column[], status: string): string {
  return columns.find((column) => column.id === status)?.label ?? status
}

export const PRIORITY_TONE: Record<string, 'neutral' | 'warning' | 'danger' | 'accent'> = {
  low: 'neutral',
  medium: 'accent',
  high: 'warning',
  urgent: 'danger',
}

export function priorityTone(priority: string): 'neutral' | 'warning' | 'danger' | 'accent' {
  return PRIORITY_TONE[priority] ?? 'neutral'
}

/** Display text for a configured priority value (`high` → `High`). */
export function priorityLabel(priority: string): string {
  return priority ? priority.charAt(0).toUpperCase() + priority.slice(1) : priority
}

export type StatusTone = 'ghost' | 'faint' | 'ink' | 'warn' | 'ok'

const STEP_TONE: Record<StatusStep, StatusTone> = {
  unknown: 'ghost',
  start: 'ghost',
  ready: 'faint',
  progress: 'ink',
  review: 'warn',
  done: 'ok',
  canceled: 'ghost',
}

/** The step of a status and its tone (chat cards colour by it). */
export function statusGlyph(columns: Column[], status: string, doneStatus: string, canceledStatus: string | null) {
  const step = statusStep(columns, status, doneStatus, canceledStatus)
  return { step, tone: STEP_TONE[step] }
}

/** The status glyph of a column: dashed backlog, open to do, half in progress, pie in review, check done. */
export function StatusGlyph(props: {
  columns: Column[]
  status: string
  doneStatus: string
  canceledStatus: string | null
}) {
  return <ColumnStatusIcon {...props} />
}

/** A priority as a quiet badge: signal bars and the word. */
export function PriorityChip({ priority, priorities }: { priority: string; priorities: string[] }) {
  return (
    <ShadcnBadge
      className="kb-priority-badge"
      data-rank={priorityRank(priority, priorities) === 0 ? 'top' : undefined}
      variant="outline"
    >
      <PriorityIcon priorities={priorities} priority={priority} />
      {priorityLabel(priority)}
    </ShadcnBadge>
  )
}

/** The status as a quiet picker (glyph + column name). */
export function StatusPicker({
  columns,
  status,
  doneStatus,
  canceledStatus,
  disabled,
  onChange,
}: {
  columns: Column[]
  status: string
  doneStatus: string
  canceledStatus: string | null
  disabled?: boolean
  onChange: (status: string) => void
}) {
  return (
    <StatusMenu
      canceledStatus={canceledStatus}
      columns={columns}
      disabled={disabled}
      doneStatus={doneStatus}
      onChange={onChange}
      quiet
      status={status}
    />
  )
}

/** The priority as a quiet picker (signal bars + word). */
export function PriorityPicker({
  priority,
  priorities,
  disabled,
  onChange,
}: {
  priority: string
  priorities: string[]
  disabled?: boolean
  onChange: (priority: string) => void
}) {
  return <PriorityMenu disabled={disabled} onChange={onChange} priorities={priorities} priority={priority} quiet />
}

/** The lucide icon a pill names (`alarm-clock` is `AlarmClock`); a tag when the name is unknown. */
export function pillIcon(name: string): LucideIcon {
  const pascal = name
    .trim()
    .split(/[^a-z0-9]+/i)
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join('')
  const icon = (lucide as unknown as Record<string, LucideIcon | undefined>)[pascal]
  return icon && (typeof icon === 'function' || typeof icon === 'object') ? icon : Tag
}

/** The pills another worker pinned on a ticket, as secondary badges. Nothing when there are none. */
export function Pills({ pills }: { pills: Pill[] | undefined }) {
  if (!pills?.length) return null
  return (
    <span className="kb-pills">
      {pills.map((pill, index) => {
        const Icon = pillIcon(pill.icon)
        return (
          <ShadcnBadge className="kb-pill" key={`${pill.icon}:${pill.text}:${index}`} variant="secondary">
            <Icon size={16} />
            {pill.text}
          </ShadcnBadge>
        )
      })}
    </span>
  )
}

export function NeedsYouMark({ count }: { count: number }) {
  return count > 0 ? (
    <span className="kb-needs-you" title={`${count} open ${count === 1 ? 'question' : 'questions'}`}>
      <StatusDot tone="warn" />
      needs you
    </span>
  ) : null
}
