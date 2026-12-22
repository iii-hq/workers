/**
 * The first screen of the Work tab, free of React: the projects strip with its
 * state ring, the counts, the briefing's one line and which rows Needs you
 * shows. Every number comes from the summary, the one iii cloud reads too.
 *
 * One order of states everywhere: waits for you, stuck, running, idle.
 */

import { answersOf } from './approval'
import { askingOf, commitsOf, isTerminalAgent, isTerminalWait, money, projectLetter, stuckTotal, terminalAgentWord, waitTotal } from './company'
import { activityWord, type QueueEntry, queueEntries } from './model'
import { type MessageRowModel, type PersonRow, perPerson } from './model-messages'
import { rowKindOf, rowKindWord, rowTitle } from './model-work'
import type { ActivitySummary, AttentionAction, AttentionItem, ChatKey, OtherMachines, ProjectRow, StartedWork, SummaryCounts, SummaryResponse } from './types'

export type StateKind = 'wait' | 'stuck' | 'run' | 'idle'

export type StateCounts = Record<StateKind, number>

export const STATE_ORDER: readonly StateKind[] = ['wait', 'stuck', 'run', 'idle']

export function stateCounts(c: SummaryCounts): StateCounts {
  return { wait: waitTotal(c), stuck: stuckTotal(c), run: c.running, idle: c.idle ?? 0 }
}

// --- the ring -----------------------------------------------------------------------------

export interface RingSegment {
  kind: StateKind
  /** Percent of the ring where it starts, clockwise from the top. */
  from: number
  /** Percent of the ring it covers. */
  length: number
}

const RING_GAP = 2.5
/** The shortest slot a state gets, its gap included: one item still shows. */
const RING_MIN = 10

/** One segment per state, each as long as its share; one state alone, or nothing, is a whole ring. */
export function ringSegments(counts: StateCounts): RingSegment[] {
  const present = STATE_ORDER.filter((k) => counts[k] > 0)
  if (present.length <= 1) return [{ kind: present[0] ?? 'idle', from: 0, length: 100 }]
  const total = present.reduce((n, k) => n + counts[k], 0)
  const small = present.filter((k) => (counts[k] / total) * 100 < RING_MIN)
  const room = 100 - small.length * RING_MIN
  const rest = present.filter((k) => !small.includes(k)).reduce((n, k) => n + counts[k], 0)
  let at = 0
  return present.map((kind) => {
    const slot = small.includes(kind) ? RING_MIN : (counts[kind] / rest) * room
    const segment = { kind, from: at, length: slot - RING_GAP }
    at += slot
    return segment
  })
}

// --- the projects strip -----------------------------------------------------------------------

export interface ProjectChip {
  id: string
  name: string
  letter: string
  counts: StateCounts
  /** "$x.xx"; nothing spent is "$0.00", and a cost nobody said is "not measured". */
  spend: string
  badge: { tone: 'warn' | 'alert'; n: number } | null
  /** "Project X: 2 wait for you, 1 stuck, 3 running, $1.20 today". */
  label: string
}

function stateWords(c: StateCounts): string[] {
  const out: string[] = []
  if (c.wait > 0) out.push(`${c.wait} ${c.wait === 1 ? 'waits' : 'wait'} for you`)
  if (c.stuck > 0) out.push(`${c.stuck} stuck`)
  if (c.run > 0) out.push(`${c.run} running`)
  return out.length === 0 ? ['idle'] : out
}

/** What waits, in amber; when nothing waits, what is stuck, in red. */
export function badgeOf(c: StateCounts): ProjectChip['badge'] {
  if (c.wait > 0) return { tone: 'warn', n: c.wait }
  return c.stuck > 0 ? { tone: 'alert', n: c.stuck } : null
}

export function projectChip(id: string, name: string, c: SummaryCounts): ProjectChip {
  const counts = stateCounts(c)
  const spend = money(c.spend.cost_usd)
  return { id, name, letter: projectLetter(name), counts, spend, badge: badgeOf(counts), label: `${name}: ${[...stateWords(counts), c.spend.cost_usd === null ? 'spend not measured' : `${spend} today`].join(', ')}` }
}

function rankOf(c: StateCounts): number {
  const at = STATE_ORDER.findIndex((k) => c[k] > 0)
  return at < 0 ? STATE_ORDER.length : at
}

/** Every project the machine knows, the ones that wait first, then stuck, running and idle. */
export function projectChips(summary: SummaryResponse, projects: readonly ProjectRow[]): ProjectChip[] {
  const names = new Map(projects.map((p) => [p.id, p.name]))
  return summary.projects
    .map((p, i) => ({ chip: projectChip(p.project_id, p.name || names.get(p.project_id) || p.project_id, p), i }))
    .sort((a, b) => rankOf(a.chip.counts) - rankOf(b.chip.counts) || a.i - b.i)
    .map((x) => x.chip)
}

/** How many chips fit, given their widths; when some do not, the "+n" chip needs its own room. */
export function chipsThatFit(widths: readonly number[], room: number, gap: number, more: number): number {
  const all = widths.reduce((n, w) => n + w, 0) + gap * Math.max(0, widths.length - 1)
  if (all <= room) return widths.length
  let used = more
  let n = 0
  for (const w of widths) {
    if (used + gap + w > room) break
    used += gap + w
    n += 1
  }
  return n
}

/** "+n idle", or "+n more" when one of them is not. */
export function moreChips(hidden: readonly ProjectChip[]): { text: string; label: string } {
  const idle = hidden.every((c) => rankOf(c.counts) >= STATE_ORDER.indexOf('idle'))
  const n = hidden.length
  const projects = `Show ${n} more ${n === 1 ? 'project' : 'projects'}`
  return idle ? { text: `+${n} idle`, label: `${projects}, all idle` } : { text: `+${n} more`, label: projects }
}

export interface OthersChip {
  name: string
  /** "iii cloud", or "n offline". */
  sub: string
  waiting: number
  offline: boolean
  label: string
}

/** The person's other machines, as counts only: their names stay in iii cloud. */
export function othersChip(o: OtherMachines | null | undefined): OthersChip | null {
  if (!o || o.machines <= 0) return null
  const offline = o.offline ?? 0
  const name = `${o.machines} ${o.machines === 1 ? 'machine' : 'machines'}`
  const waiting = o.waiting ?? o.needing_you
  const waits = waiting > 0 ? [`${waiting} ${waiting === 1 ? 'waits' : 'wait'} for you`] : []
  const words = [...waits, ...(offline > 0 ? [`${offline} offline`] : [])]
  return { name, sub: offline > 0 ? `${offline} offline` : 'iii cloud', waiting, offline: offline > 0, label: `Your ${o.machines === 1 ? 'other machine' : `${o.machines} other machines`}${words.length ? `: ${words.join(', ')}` : ''}. Open in iii cloud` }
}

// --- the counts --------------------------------------------------------------------------------

/** The machine's counts, or one project's while the page is filtered by it. */
export function countsOf(summary: SummaryResponse, projectId: string | null): StateCounts {
  const parts = projectId ? summary.projects.filter((p) => p.project_id === projectId) : [...summary.projects, summary.other_work]
  const out: StateCounts = { wait: 0, stuck: 0, run: 0, idle: 0 }
  for (const p of parts) {
    const c = stateCounts(p)
    for (const k of STATE_ORDER) out[k] += c[k]
  }
  return out
}

export interface CountWord {
  id: 'heavy' | 'run' | 'stuck' | 'idle' | 'outside' | 'schedules' | 'paused'
  n: number
  word: string
}

/** "n running · n stuck · n idle · n outside iii": running always, the rest when there is any; a heavy one comes first. */
export function countLine(c: StateCounts, more: { heavy: number; outside: number }): CountWord[] {
  const all: CountWord[] = [
    { id: 'heavy', n: more.heavy, word: 'heavy' },
    { id: 'run', n: c.run, word: 'running' },
    { id: 'stuck', n: c.stuck, word: 'stuck' },
    { id: 'idle', n: c.idle, word: 'idle' },
    { id: 'outside', n: more.outside, word: 'outside iii' },
  ]
  return all.filter((w) => w.id === 'run' || w.n > 0)
}

// --- the briefing in one line -------------------------------------------------------------------

export interface BriefingWord {
  id: 'done' | 'failed' | 'browser'
  n: number
  text: string
}

/** Browsers that got a chat key inside the briefing's window and can still use it. */
export function newBrowsers(keys: readonly ChatKey[] | undefined, from: number): number {
  return (keys ?? []).filter((k) => k.blocked_at == null && k.created_at != null && k.created_at >= from).length
}

export function briefingLine(summary: SummaryResponse, browsers: number): BriefingWord[] {
  const all = [...summary.projects, summary.other_work]
  const done = all.reduce((n, c) => n + c.advanced.total, 0)
  const failed = all.reduce((n, c) => n + c.stuck.failed, 0)
  const words: BriefingWord[] = [
    { id: 'done', n: done, text: `${done} done` },
    { id: 'failed', n: failed, text: `${failed} failed` },
    { id: 'browser', n: browsers, text: `${browsers} new ${browsers === 1 ? 'browser' : 'browsers'}` },
  ]
  return words.filter((w) => w.n > 0)
}

// --- Needs you --------------------------------------------------------------------------------------

export const NEED_ROWS = 5
/** What the panel lists: what waits, and what failed, which is stuck and not in the number. An orphan is a row of the tree. */
export function asks(item: Pick<AttentionItem, 'kind' | 'waits'>): boolean {
  return item.waits === true || item.kind === 'failure'
}

/** Over the Attention list: the number of its tab, then what is in the list and asks nothing. */
export function attentionLine(waiting: number, entries: readonly QueueEntry[]): string {
  const told = entries.filter((e) => !e.item.waits).length
  const critical = entries.filter((e) => e.item.severity === 'critical').length
  return [`${waiting} ${waiting === 1 ? 'needs' : 'need'} you`, told > 0 ? `${told} to know about` : null, critical > 0 ? `${critical} critical` : null].filter(Boolean).join(' · ')
}

/** An agent stopped until the person answers: it shows whatever the screen is filtered by. */
export const holds = (item: Pick<AttentionItem, 'kind' | 'waits'>): boolean => item.waits === true && (item.kind === 'approval' || item.kind === 'question')

/** What each work the person just started is stopped at, by its id. */
export function startedAsks(works: readonly Pick<StartedWork, 'activity_id'>[], items: readonly AttentionItem[], known: readonly ActivitySummary[]): Map<string, QueueEntry> {
  const mine = new Set(works.map((w) => w.activity_id))
  const { shown } = queueEntries(items.filter((i) => holds(i) && i.activity_id != null && mine.has(i.activity_id)), [...known], items.length)
  const asks = new Map<string, QueueEntry>()
  for (const entry of shown) if (!asks.has(entry.item.activity_id as string)) asks.set(entry.item.activity_id as string, entry)
  return asks
}

/** People first, and never so many that what an agent asks leaves the list. */
const PEOPLE_ROWS = 3

export interface NeedRows {
  people: PersonRow[]
  entries: QueueEntry[]
  /** What has no row here. */
  more: number
}

export function needRows(messages: readonly MessageRowModel[], entries: readonly QueueEntry[], total: number, cap = NEED_ROWS): NeedRows {
  const everyone = perPerson(messages)
  const people = everyone.slice(0, Math.max(PEOPLE_ROWS, cap - entries.length))
  const waiting = entries.filter((e) => e.item.waits)
  const failed = entries.filter((e) => !e.item.waits)
  const room = cap - people.length
  const rows = [...waiting, ...failed].slice(0, room)
  // A person's row stands for every message of theirs; `total` is only what waits.
  const shown = people.reduce((n, p) => n + p.all.length, 0) + Math.min(room, waiting.length)
  return { people, entries: rows, more: Math.max(0, total - shown) + failed.length - (rows.length - Math.min(room, waiting.length)) }
}

/** The step a run failed at, when the page knows it. */
export function failedStep(run: Pick<ActivitySummary, 'id'> | null, rows: readonly ActivitySummary[]): string | null {
  if (!run) return null
  const step = rows.find((a) => a.parent_id === run.id && a.observed_state === 'failed')
  return step ? step.name || step.label : null
}

/** Old data keeps its shape and says from when it is: "As of 14:02". */
export function asOf(at: number, now = Date.now()): string {
  const d = new Date(at)
  const time = `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`
  const sameDay = new Date(now).toDateString() === d.toDateString()
  return sameDay ? `As of ${time}` : `As of ${d.toLocaleDateString('en', { month: 'short', day: 'numeric' })}, ${time}`
}


// --- a row of Needs you -------------------------------------------------------------------------------

/** The name of what asks: never its kind. What is about the machine or a channel, and no work, says which one. */
export function nameOfWork(item: Pick<AttentionItem, 'activity_kind' | 'activity_label' | 'subject'> & { id?: string; title?: string | null }, activity: ActivitySummary | null): string {
  // The chat that checked them may be of a fix that is live already.
  const commits = commitsOf(item)
  if (commits) return commits
  const asking = askingOf(item)
  if (asking) return asking.who
  if (!activity && (item.subject?.type === 'machine' || item.subject?.type === 'channel')) return item.subject.value
  if (!activity) return activityWord(item, null) ?? 'This work'
  if (isTerminalAgent(activity.kind)) return terminalAgentWord(activity)
  return rowTitle(activity, rowKindOf(activity, null)).name
}

export interface RowButton {
  key: string
  label: string
  action: AttentionAction
  /** What the button sends at once: a choice of the question. */
  input?: string
}

/** It only opens what waits; the others answer it. */
export function opens(b: RowButton): boolean {
  return b.action.open != null || ['inspect', 'open_chat', 'see_list'].includes(b.action.id)
}

/** The buttons of a row, the first one leads: a question's first two choices, then the way to write one. */
export function rowButtons(item: AttentionItem): RowButton[] {
  const of = (action: AttentionAction, label = action.label): RowButton => ({ key: action.id, label, action })
  if (isTerminalWait(item)) {
    const open: AttentionAction = item.actions.find((a) => a.open) ?? { id: 'open_pane', label: 'Open pane', open: { page_id: 'tmux' } }
    return [of(open, 'Open pane'), ...item.actions.filter((a) => !a.open && a.id !== 'inspect').map((a) => of(a))].slice(0, 3)
  }
  const answer = item.actions.find((a) => a.input)
  if (item.kind === 'question' && answer) {
    const choices = (answer.input?.options ?? []).slice(0, 2)
    return [...choices.map((c) => ({ key: `${answer.id}:${c}`, label: c, action: answer, input: c })), of(answer, 'Answer…')]
  }
  if (item.kind === 'failure') {
    const lead = [item.actions.find((a) => a.id === 'restart'), item.actions.find((a) => a.id === 'inspect')].filter((a) => a != null)
    if (lead.length > 0) return [...lead, ...(lead.length === 1 ? item.actions.filter((a) => a.id === 'dismiss') : [])].map((a) => of(a, a.id === 'inspect' ? 'Open' : a.label))
  }
  return answersOf(item).slice(0, 3).map((a) => of(a, a.id === 'inspect' ? 'Open' : a.label))
}

/** Who receives on a channel, or who asks to. */
export const isAboutChannel = (item: Pick<AttentionItem, 'activity_id' | 'subject'>): boolean => !item.activity_id && item.subject?.type === 'channel'

/** A phone row has one button, or Deny and Approve as two squares; what is about a channel has both of its answers. */
export function phoneButtons(item: AttentionItem): RowButton[] {
  const all = rowButtons(item)
  if (isAboutChannel(item)) return all.slice(0, 2)
  const deny = all.find((b) => b.action.id === 'deny')
  const approve = all.find((b) => b.action.id === 'approve')
  if (deny && approve) return [deny, approve]
  const answer = all.find((b) => b.label === 'Answer…')
  return answer ? [{ ...answer, label: 'Answer' }] : all.slice(0, 1)
}

/** The title without the name already in bold before it; the machine may still know a new session by its kind. */
export function afterName(title: string, name: string): string {
  const said = [name, rowKindWord('agent')].find((n) => title.startsWith(`${n} `))
  return said ? title.slice(said.length + 1) : title
}

/** "Release failed" of the item is the row's verb. */
export function failureWords(title: string | null, name: string, step: string | null): string {
  if (step) return `failed at ${step}`
  return !title || title === name ? 'failed' : afterName(title, name)
}
