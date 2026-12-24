/**
 * The last picture of the machine (contract 5.8.2): what the page shows, greyed, while the machine starts, and the
 * few rows the Console shows before this page is even here. It never leaves this browser, and it holds names, kinds,
 * states and times: no text of a message, a question or an answer, no command and no path.
 */

import type { RememberedPage, RememberedRow } from '@iii-dev/console-ui'
import { STATE_ORDER, type StateKind, nameOfWork } from './first'
import { queueEntries } from './model'
import { isMessageItem, type MessageRowModel } from './model-messages'
import { inOutsidePart } from './model-outside'
import { isWorker, nameIn, rowKindIn, statusOf } from './model-work'
import { whenText } from './schedules-model'
import type { WorkSnapshot } from './api'
import type { ActivitySummary, AttentionItem, ProjectRow, SummaryResponse } from './types'

const KEY = 'control-plane:last'
/** Above this the browser keeps only the Console's rows. */
const MAX_CHARS = 512 * 1024
const MAX_ROWS = 50
const VERSION = 2

export interface Picture {
  v: number
  at: number
  /** The machine's name, for "Starting …". */
  machine: string | null
  work: WorkSnapshot
  /** The messages that waited, without what they say. */
  messages: MessageRowModel[]
  summary: SummaryResponse | null
}

/** A name that is a command line or a path says the kind of thing instead. */
const plainName = (name: string, instead: string) => (/[\\/]|\s-|=/.test(name) ? instead : name)

/** A code such as `idle`, never a sentence. */
const code = (value: string | null | undefined) => (value && /^[\w.:-]+$/.test(value) ? value : null)

function keepActivity(a: ActivitySummary): ActivitySummary {
  const name = a.attributes?.name
  return {
    id: a.id,
    kind: a.kind,
    label: a.label,
    name: plainName(a.name, a.label),
    provider: a.provider,
    project_id: a.project_id,
    parent_id: a.parent_id,
    root_id: a.root_id,
    owner: null,
    management: a.management,
    desired_state: a.desired_state,
    observed_state: a.observed_state,
    health: a.health,
    reason: code(a.reason),
    capabilities: a.capabilities,
    started_at: a.started_at,
    finished_at: a.finished_at,
    cpu_percent: a.cpu_percent,
    rss_bytes: a.rss_bytes,
    ports: a.ports,
    attention_count: a.attention_count,
    cp_rev: a.cp_rev,
    started_from: a.started_from,
    used_by_count: a.used_by_count,
    parent_ended: a.parent_ended,
    next_run_at: a.next_run_at,
    attributes: { where: a.attributes?.where, port: a.attributes?.port, name: typeof name === 'string' ? plainName(name, a.label) : undefined },
  }
}

/** Who or which work, the kind and the time; the buttons keep their words, not the choices of a question. */
function keepItem(i: AttentionItem): AttentionItem {
  return {
    id: i.id,
    activity_id: i.activity_id,
    project_id: i.project_id,
    source: i.source,
    kind: i.kind,
    severity: i.severity,
    title: null,
    description: null,
    actions: i.actions.map(({ id, label, style, input }) => ({ id, label, style, input: input && { type: input.type } })),
    state: i.state,
    created_at: i.created_at,
    activity_kind: i.activity_kind,
    activity_label: i.activity_label,
  }
}

const keepProject = (p: ProjectRow): ProjectRow => ({ id: p.id, name: plainName(p.name, 'Project'), color: p.color, active_count: p.active_count, attention_count: p.attention_count })

export function pictureOf(now: { work: WorkSnapshot; messages: readonly MessageRowModel[]; summary: SummaryResponse | null; machine: string | null }): Picture {
  const { work, summary } = now
  return {
    v: VERSION,
    at: work.at,
    machine: now.machine,
    work: {
      active: work.active.map(keepActivity),
      completed: work.completed.map(keepActivity),
      attention: work.attention.map(keepItem),
      together: [],
      openAttention: work.openAttention,
      projects: work.projects.map(keepProject),
      status: work.status,
      at: work.at,
    },
    messages: now.messages.map((m) => ({ ...m, firstLine: '' })),
    summary: summary && { ...summary, projects: summary.projects.map((p) => ({ ...p, name: plainName(p.name, 'Project') })) },
  }
}

const ROW_STATE: Record<StateKind, RememberedRow['state']> = { wait: 'waits', stuck: 'stuck', run: 'running', idle: 'idle' }

/** What the Console draws before this page is back: who waits, what is stuck, what runs, then the rest. */
export function rowsOf(picture: Picture): RememberedRow[] {
  const { active, completed, attention, at } = picture.work
  const rows: Record<StateKind, RememberedRow[]> = { wait: [], stuck: [], run: [], idle: [] }
  const add = (kind: StateKind, name: string, detail: string) => rows[kind].push({ name, state: ROW_STATE[kind], detail })
  for (const m of picture.messages) if (m.project) add('wait', m.who, 'Waits for you')
  const items = attention.filter((i) => i.kind !== 'resource_warning' && !isMessageItem(i))
  const said = new Set<string>()
  for (const { item, activity } of queueEntries(items, [...active, ...completed], items.length).shown) {
    if (activity) said.add(activity.id)
    const stuck = item.kind === 'failure' || item.kind === 'orphan'
    add(stuck ? 'stuck' : 'wait', nameOfWork(item, activity), item.kind === 'failure' ? 'Failed' : stuck ? 'Orphan' : 'Waits for you')
  }
  const byId = new Map(active.map((a) => [a.id, a]))
  const clock = { timezone: '', now: at, offsets: [{ from: 0, seconds: new Date(at).getTimezoneOffset() * -60 }] }
  for (const a of active) {
    if (said.has(a.id) || isWorker(a) || inOutsidePart(a) || a.kind.startsWith('message.')) continue
    const s = statusOf(a, rowKindIn(a, byId), { orphan: false, heavy: null, waitsOn: null, terminalWaits: false, noAgent: false, now: at })
    add(s.dot === 'warn' ? 'wait' : s.dot === 'alert' ? 'stuck' : s.dot === 'accent' ? 'run' : 'idle', nameIn(a, byId), a.next_run_at ? whenText(clock, a.next_run_at, at) : s.word)
  }
  return STATE_ORDER.flatMap((k) => rows[k]).slice(0, MAX_ROWS)
}

export const rememberedOf = (picture: Picture): RememberedPage => ({ title: picture.machine ?? '', at: picture.at, rows: rowsOf(picture) })

/** The browser may refuse to store it: the page then starts without a picture. */
export function savePicture(picture: Picture): void {
  try {
    const text = JSON.stringify(picture)
    if (text.length > MAX_CHARS) localStorage.removeItem(KEY)
    else localStorage.setItem(KEY, text)
  } catch {
    // no room, or no storage
  }
}

export function readPicture(): Picture | null {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Picture | null
    return saved?.v === VERSION && Array.isArray(saved.work?.active) && Array.isArray(saved.messages) ? saved : null
  } catch {
    return null
  }
}
