/**
 * The app's state (design §10): the board as lanes, the configuration that
 * came with it, the agents, projects and releases, the filters, the last
 * visit and this app's own writes; and the actions on them: reading the board
 * and its pages, the live `kanban::on-change` observer, moving a card. One VM
 * per worker, so module state is the app's. The open questions are in
 * waiting.ts, how the person looks at it all in choices.ts.
 */

import { batch, createSignal, IiiError, iii } from '@iii-dev/native-ui'
import {
  type Agent,
  type BoardRead,
  type ChangeEvent,
  CONFIG_EVENT,
  type Column,
  FIRST_PAGE,
  type Inbox,
  kanban,
  listen,
  listenNotices,
  type Project,
  type Release,
  type Remote,
  type Summary,
  type Ticket,
  Unsaid,
  type Which,
} from './api'
import {
  allRows,
  appendPage,
  applyRead,
  applyWrite,
  findRow,
  isComplete,
  isLate,
  type Lane,
  newMemo,
  partial,
  placeMove,
  upsert,
  type Write,
  type WriteKind,
} from './board'
import { kept, lookAt, which } from './boards'
import { forgetColumns, restoreColumns } from './choices'
import {
  coerceFilters,
  EMPTY_FILTERS,
  type Filters,
  isEmpty,
  type MatchContext,
  validVisit,
  withoutScope,
} from './filters'

// ── Words ───────────────────────────────────────────────────────────────────

export const OFFLINE = 'The engine is not connected'

/** The person-facing reason of a failed call: the engine's words, never JSON. */
export function readable(err: unknown): string {
  if (err instanceof IiiError) {
    switch (err.code) {
      case 'timeout':
        return "The engine didn't answer in time"
      case 'not_connected':
      case 'connection_lost':
        return OFFLINE
      case 'function_not_found':
        return "The kanban worker isn't running on the engine"
    }
  }
  return clean(messageOf(err)) || 'Something went wrong'
}

const messageOf = (err: unknown) => (err instanceof Error ? err.message : typeof err === 'string' ? err : '')

/** Whether the worker refused with `code` (`EDIT_CONFLICT`), which comes in front of its words. */
export const hasCode = (err: unknown, code: string): boolean =>
  (err instanceof IiiError && (err.code as string) === code) || messageOf(err).includes(`${code}: `)

/** A call that went and got no answer, or one that doesn't say: what it asked for may have been done. */
export const unsure = (err: unknown): boolean =>
  err instanceof Unsaid ||
  (err instanceof IiiError &&
    // The worker's own call to the harness ends the same way, inside another error.
    (err.code === 'timeout' || err.code === 'connection_lost' || /\btimed out\b/i.test(err.message)))

const CODE = /^(Error|IiiError|[a-z]+(_[a-z]+)+|[a-z_-]+\/[a-z_-]+):\s*/

function clean(message: string): string {
  const text = message.trim()
  if (text.startsWith('{')) {
    try {
      const v = JSON.parse(text) as Record<string, unknown>
      const inner = v.message ?? v.error
      if (typeof inner === 'string') return clean(inner)
    } catch {
      // Not JSON after all.
    }
  }
  // `invocation_failed: harness/invalid_request: already answered`: the codes, one per worker it came through, are
  // for programs.
  const rest = text.replace(CODE, '')
  if (rest !== text) return clean(rest)
  const words = text.replace(/^[A-Z][A-Z_]+: /, '')
  return words === text ? text : words.charAt(0).toUpperCase() + words.slice(1)
}

export const toast = (text: string, kind?: 'info' | 'success' | 'error') => iii.ui.toast(text, kind)
export const online = () => iii.env.online

// ── The board ───────────────────────────────────────────────────────────────

export interface BoardMeta {
  columns: Column[]
  priorities: string[]
  defaultStatus: string
  done: string
  canceled: string | null
  prefix: string
}

const [lanes, setLanes] = createSignal<Lane[]>([])
const [meta, setMeta] = createSignal<BoardMeta | null>(null)
const [loaded, setLoaded] = createSignal(false)
const [loadError, setLoadError] = createSignal<string | null>(null)
const [agents, setAgents] = createSignal<Agent[]>([])
const [projects, setProjects] = createSignal<Project[]>([])
const [releases, setReleases] = createSignal<Release[]>([])
const [paging, setPaging] = createSignal<ReadonlySet<string>>(new Set())
const [readingAll, setReadingAll] = createSignal(false)
/** What needs every card, besides a filter: the filters page's counts, the list, a question past the first rows. */
const wholeFor = new Set<'filters' | 'list' | 'asks'>()
const wantAll = () => filtering() || wholeFor.size > 0

/** `why` needs the whole board (read now, when it isn't here), or no longer does (reads page again). */
export function needWhole(why: 'filters' | 'list' | 'asks', on: boolean): void {
  if (!on) wholeFor.delete(why)
  else if (!wholeFor.has(why)) {
    wholeFor.add(why)
    if (meta()) readAll()
  }
}
/** How far a lane was paged (the first page, then each Load more): a quiet read keeps that many rows. */
let pagedTo = FIRST_PAGE
const [now, setNow] = createSignal(Date.now())

export { agents, lanes, loadError, loaded, meta, now, paging, projects, readingAll, releases, setNow }

/** The team's board of this machine: null without one. */
const [remote, setRemote] = createSignal<Remote | null>(null)
const [inbox, setInbox] = createSignal<Inbox | null>(null)

export { inbox, remote, which }

const memo = newMemo()

export const complete = () => isComplete(lanes())
export const columns = () => meta()?.columns ?? []

/** The writes that arrive while a read is out, replayed over it (the console UI's journal). */
let pending = 0
let journal: Write[] = []
const begin = () => {
  pending += 1
  return journal.length
}
const end = () => {
  pending -= 1
  if (pending === 0) journal = []
}
/** Lanes whose page is out and that a write changed meanwhile. */
const touched = new Set<string>()

/** A card as the worker has it (an event, a write's answer). */
export function write(summary: Summary, kind: WriteKind = {}): void {
  // The answer of a write made before the person went to the other board.
  if ((summary.board ?? 'local') !== which()) return
  if (pending) journal.push({ summary, kind })
  for (const id of paging()) touched.add(id)
  setLanes((current) => applyWrite(current, summary, memo, kind))
}

/** The card fields of a ticket (a write answers with the whole ticket). */
export function summaryOf(t: Ticket): Summary {
  return {
    id: t.id,
    key: t.key,
    title: t.title,
    status: t.status,
    priority: t.priority,
    assignee: t.assignee,
    assignee_owner: t.assignee_owner,
    labels: t.labels,
    pills: t.pills,
    order: t.order,
    created_at: t.created_at,
    updated_at: t.updated_at,
    deleted_at: t.deleted_at,
    comment_count: t.comment_count,
    parent_id: t.parent_id,
    project_id: t.project_id,
    release_id: t.release_id,
    open_questions: t.open_questions,
    ...(t.board ? { board: t.board } : {}),
  }
}

function applyMeta(read: BoardRead): void {
  setMeta({
    columns: read.columns.map((c) => ({ id: c.id, label: c.label, stage: c.stage })),
    priorities: read.priorities.length ? read.priorities : ['low', 'medium', 'high', 'urgent'],
    defaultStatus: read.default_status,
    done: read.done_status,
    canceled: read.canceled_status,
    prefix: read.id_prefix,
  })
  setProjects(read.projects)
  setReleases(read.releases)
}

let loadSeq = 0

export type LoadResult = 'applied' | 'superseded' | 'failed'

/**
 * Reads the board: every row with a filter on (the filters need them all),
 * else as many rows per column as the person paged to (at least the first
 * page). Only the newest read is applied (an older one resolves
 * `superseded`); the moves still out are drawn again over it; `quiet` reads
 * show no error over a board already on screen.
 */
export async function load(quiet = false): Promise<LoadResult> {
  const token = ++loadSeq
  const from = begin()
  const all = wantAll()
  const limit = Math.ceil(Math.max(FIRST_PAGE, pagedTo) / FIRST_PAGE) * FIRST_PAGE
  // The newest read is the one that counts: a whole one before it won't be applied.
  setReadingAll(all)
  try {
    const read = await kanban.board(all ? undefined : limit)
    if (token !== loadSeq) return 'superseded'
    batch(() => {
      applyMeta(read)
      let next = applyRead(read, journal.slice(from), memo)
      // A move the worker has not answered yet: this read was answered before it, so it is drawn again.
      for (const [id, move] of optimistic) {
        if (memo.versions.get(id) === move.version) next = placeMove(next, id, move.status, move.index, memo.placed)
      }
      setLanes(next)
      setLoadError(null)
      setLoaded(true)
    })
    // Something came to need every card while the first rows were being read.
    if (!all && wantAll()) readAll()
    void readVisit()
    return 'applied'
  } catch (err) {
    if (token !== loadSeq) return 'superseded'
    if (!quiet || !meta()) setLoadError(readable(err))
    setLoaded(true)
    return 'failed'
  } finally {
    end()
    if (token === loadSeq) setReadingAll(false)
  }
}

/** The whole board, when something needs it. A failure shows (what is on screen would be short). */
export function readAll(): void {
  if (complete() || readingAll()) return
  void load()
}

/** The next page of a partial lane (`endReached`, Load more). */
export async function more(id: string): Promise<void> {
  const lane = lanes().find((l) => l.id === id)
  if (!lane || !partial(lane) || paging().has(id) || !online()) return
  setPaging((s) => new Set(s).add(id))
  touched.delete(id)
  const had = lane.rows.length
  const board = which()
  try {
    const page = await kanban.page(id, had)
    if (which() !== board) return
    const changed = touched.has(id)
    const next = appendPage(lanes(), id, page.rows, page.total, memo, changed)
    setLanes(next)
    const after = next.find((l) => l.id === id)
    if (after) pagedTo = Math.max(pagedTo, after.rows.length)
    // The lane changed while the page was out (its offset may have skipped or repeated a row), or nothing new
    // came while it is still partial: the rows are out of step with the column. One read sets them right.
    if (changed || (after && partial(after) && after.rows.length === had)) void load(true)
  } catch (err) {
    if (which() === board) toast(`Couldn't read more of ${lane.label}: ${readable(err)}`, 'error')
  } finally {
    touched.delete(id)
    setPaging((s) => {
      const next = new Set(s)
      next.delete(id)
      return next
    })
  }
}

let planTimer: number | undefined

/** A card names a project or release the app has not heard of: read the board again, after the burst. */
function planSoon(): void {
  if (planTimer !== undefined) clearTimeout(planTimer)
  planTimer = setTimeout(() => {
    planTimer = undefined
    void load(true)
  }, 400)
}

/** Who a ticket can go to: the people of the board on screen, then this machine's agents. */
export async function loadAgents(): Promise<void> {
  const board = which()
  const [profiles, team] = await Promise.all([
    kanban.agents().catch(() => null),
    // An older worker has no people.
    kanban.people().catch(() => null),
  ])
  if (which() !== board) return
  const people = team?.team
    ? team.people
        // Oneself is `user`, team or no team.
        .filter((p) => !p.you)
        .map((p) => ({ id: p.id, name: p.label, color: null, person: true, gone: !p.active }))
    : agents().filter((a) => a.person && !team)
  // What could not be read stays as it was: the next visible read tries again.
  setAgents([...people, ...(profiles ?? agents().filter((a) => !a.person))])
}

// ── The two boards ──────────────────────────────────────────────────────────

let remoteAsked = 0

/** Whether this machine has a team's board and how it is. One that is gone leaves the screen. */
export async function readRemote(): Promise<void> {
  const ask = ++remoteAsked
  try {
    const next = await kanban.remote()
    if (ask !== remoteAsked) return
    setRemote(next)
    if (!next && which() === 'team') switchBoard('local')
  } catch {
    // The board says what is wrong; the next visible read tries again.
  }
}

const leaving: (() => void)[] = []
/** Something else that is of the board on screen alone: `forget` runs once the person is on the other one. */
export const onSwitch = (forget: () => void): void => {
  leaving.push(forget)
}

/** Everything on screen is of one board: nothing of it carries over to the other. */
function clearBoard(): void {
  loadSeq += 1
  journal = []
  optimistic.clear()
  touched.clear()
  pagedTo = FIRST_PAGE
  visitRead = false
  if (planTimer !== undefined) clearTimeout(planTimer)
  planTimer = undefined
  setLanes([])
  setMeta(null)
  setLoaded(false)
  setLoadError(null)
  setAgents([])
  setProjects([])
  setReleases([])
  setPaging(new Set<string>())
  setReadingAll(false)
  setLastVisit(null)
  setFiltersSignal(EMPTY_FILTERS)
  forgetColumns()
  wholeFor.delete('asks')
  for (const forget of leaving) forget()
}

/** Shows the other board, as it was left. */
export function switchBoard(next: Which): void {
  if (which() === next) return
  stampVisit()
  batch(() => {
    lookAt(next)
    clearBoard()
  })
  iii.storage.set('board', next).catch(() => {})
  void Promise.all([restoreFilters(), restoreColumns()]).finally(() => {
    if (which() === next) void load()
  })
  void loadAgents()
}

export async function readInbox(): Promise<void> {
  try {
    setInbox(await kanban.inbox())
  } catch {
    // An older worker has none; the inbox page says what is wrong.
  }
}

/** Marks notices as read: on screen at once, then at the worker. */
export async function markRead(what: { ids: string[] } | { up_to: string }): Promise<void> {
  setInbox((now) => {
    if (!now) return now
    const read = (n: { id: string; at: string }) => ('ids' in what ? what.ids.includes(n.id) : n.at <= what.up_to)
    const notices = now.notices.map((n) => (!n.read && read(n) ? { ...n, read: true } : n))
    const marked = notices.filter((n, i) => n !== now.notices[i]).length
    return { ...now, notices, unread: 'ids' in what ? Math.max(0, now.unread - marked) : 0 }
  })
  await kanban.markRead(what)
  await readInbox()
}

// ── Live ────────────────────────────────────────────────────────────────────

/** `late`: the event's card is older than what the app knows of that ticket (board.ts `isLate`); what else it says holds. */
type Listener = (event: ChangeEvent, late: boolean) => void
const listeners = new Set<Listener>()

/** The ticket screens hear every event the board applies. */
export function onChange(listener: Listener): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

function onEvent(event: ChangeEvent): void {
  const late = !!event.ticket && isLate(memo, event.ticket)
  if (event.event === CONFIG_EVENT) {
    // The columns changed, or the team's board came, went or lost its connection.
    void readRemote()
    void loadAgents()
    void load(true)
  } else if ((event.board ?? 'local') !== which()) return
  else if (event.ticket) {
    const s = event.ticket
    write(s, {
      moved: event.event === 'ticket.moved',
      entered: event.event === 'ticket.created' || event.event === 'ticket.restored',
      from: event.from,
    })
    if (
      (s.project_id && !projects().some((p) => p.id === s.project_id)) ||
      (s.release_id && !releases().some((r) => r.id === s.release_id))
    )
      planSoon()
  }
  for (const listener of [...listeners]) {
    try {
      listener(event, late)
    } catch (err) {
      iii.reportError(err)
    }
  }
}

/**
 * Observes `kanban::on-change`, then reads the board, and what `also` reads (observe first, read after `ready`). The
 * cleanup disposes the observer.
 */
export function goLive(also?: () => unknown): () => void {
  // An event the app cannot read still says the board changed: read it again, after the burst.
  const off = listen(onEvent, planSoon)
  const offNotices = listenNotices(() => void readInbox())
  let live = true
  void off.ready.then(() => {
    if (!live) return
    void load(!!meta())
    also?.()
  })
  void readRemote()
  void loadAgents()
  void readInbox()
  return () => {
    live = false
    off()
    offNotices()
  }
}

// ── Moving ──────────────────────────────────────────────────────────────────

/** The writes of one card go one after the other: a second drop must not overtake the first. */
const tails = new Map<string, Promise<unknown>>()
/** Moves on screen that the worker has not answered yet, with the card's version when they were made. */
const optimistic = new Map<string, { status: string; index?: number; version: number | undefined }>()

/**
 * Moves card `id` to `status` at `index` (absent = the end of the column):
 * on screen at once, then the worker; a failure says why and reads the board
 * again, and when that read fails too, puts this card back where it was
 * (unless a newer write of it came meanwhile). Resolves with the ticket the
 * worker returned, or null.
 */
export function moveTicket(id: string, status: string, index?: number, from?: string): Promise<Ticket | null> {
  const row = findRow(lanes(), id)
  // The column it leaves, for the counts when the board does not hold the card (a partial lane).
  const left = row?.status ?? from
  if (!online()) {
    toast(OFFLINE, 'error')
    return Promise.resolve(null)
  }
  const at = row
    ? (lanes()
        .find((l) => l.id === row.status)
        ?.rows.findIndex((r) => r.id === id) ?? -1)
    : -1
  const version = memo.versions.get(id)
  // Its own: the person may be on the other one when its turn comes.
  const board = which()
  const pending = { status, index, version }
  optimistic.set(id, pending)
  setLanes((current) => placeMove(current, id, status, index, memo.placed))
  const save = async (): Promise<Ticket | null> => {
    const from = begin()
    try {
      const ticket = await kanban.move(id, status, index, board)
      if (optimistic.get(id) === pending) optimistic.delete(id)
      noteOwn(ticket)
      write(summaryOf(ticket), { moved: true, from: left })
      // Another card changed while this one was out (its place was drawn against a guess), or nothing changed.
      if (which() !== board) return ticket
      const crowded = journal.slice(from).some((w) => w.summary.id !== id)
      if (crowded || (row && Date.parse(ticket.updated_at) <= Date.parse(row.updated_at))) void load(true)
      return ticket
    } catch (err) {
      if (optimistic.get(id) === pending) optimistic.delete(id)
      toast(`Couldn't move ${row?.key ?? 'the ticket'}: ${readable(err)}`, 'error')
      if (which() !== board) return null
      if ((await load(true)) === 'failed' && row && at >= 0 && memo.versions.get(id) === version) {
        setLanes((current) => upsert(current, { ...row, order: at + 1 }, { moved: true }, memo.placed))
      }
      return null
    } finally {
      end()
    }
  }
  const job = (tails.get(id) ?? Promise.resolve()).then(save)
  tails.set(id, job)
  void job.then(() => {
    if (tails.get(id) === job) tails.delete(id)
  })
  return job
}

// ── Own writes and the last visit ───────────────────────────────────────────

const own = new Map<string, string>()
const [ownVersion, setOwnVersion] = createSignal(0)

/** A write this app made (the ticket as the worker returned it): not "changed since your last visit". */
export function noteOwn(ticket: { id: string; updated_at: string }): void {
  const known = own.get(ticket.id)
  if (known !== undefined && Date.parse(known) >= Date.parse(ticket.updated_at)) return
  own.set(ticket.id, ticket.updated_at)
  setOwnVersion((v) => v + 1)
}

/**
 * A ticket write of this app: noted as its own, and on the board at once.
 * `kind` says what the write did to its column (a create or a restore
 * enters it; a move names the column it left), so a partial lane counts it.
 */
export function wrote(ticket: Ticket, kind: WriteKind = {}): void {
  noteOwn(ticket)
  write(summaryOf(ticket), kind)
}

const [lastVisit, setLastVisit] = createSignal<string | null>(null)
let visitRead = false

/** The previous visit, read once per session (when the prefix is known). */
async function readVisit(): Promise<void> {
  const prefix = meta()?.prefix
  if (visitRead || prefix === undefined) return
  visitRead = true
  try {
    const board = which()
    const visit = validVisit(await iii.storage.get(kept(`visit:${prefix}`)))
    if (which() === board) setLastVisit(visit)
  } catch {
    // No visit: no dot.
  }
}

/** The app leaves the screen: this is the last visit for the next session. */
export function stampVisit(): void {
  const prefix = meta()?.prefix
  if (prefix === undefined) return
  iii.storage.set(kept(`visit:${prefix}`), new Date(Date.now()).toISOString()).catch(() => {})
}

/** What the filters and the "changed" dot compare against. */
export const matchContext = (): MatchContext => {
  ownVersion()
  return { lastVisit: lastVisit(), now: now(), own }
}

// ── Filters ─────────────────────────────────────────────────────────────────

const [filters, setFiltersSignal] = createSignal<Filters>(EMPTY_FILTERS)

export { filters }

export const filtering = () => !isEmpty(filters())

/** The one project on screen (`''` = the tickets of none), or null for every project, or several of them. */
export const scope = (): string | null => (filters().projects.length === 1 ? filters().projects[0] : null)
/** Filters besides the project the header names. */
export const narrowed = () => !isEmpty(withoutScope(filters()))
/** Takes the filters off; the project the header names stays. */
export const clearFilters = () => setFilters({ ...EMPTY_FILTERS, projects: scope() === null ? [] : filters().projects })

let saveTimer: number | undefined

/** Storage keeps at most 64 KiB a value (limits.maxStorageValueBytes): what is saved stays well under. */
const SAVED_MAX = 32_768

/** UTF-8 bytes of `text` (no TextEncoder in the VM). */
function utf8(text: string): number {
  let bytes = 0
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i)
    if (code < 0x80) bytes += 1
    else if (code < 0x800) bytes += 2
    else if (code >= 0xd800 && code < 0xdc00) {
      // A surrogate pair is one 4-byte character.
      bytes += 4
      i++
    } else bytes += 3
  }
  return bytes
}

/** The filters as saved: a set too big to keep (a pasted wall of text, thousands of labels) is cut down. */
export function saveable(f: Filters): { value: Filters; trimmed: boolean } {
  if (utf8(JSON.stringify(f)) <= SAVED_MAX) return { value: f, trimmed: false }
  const cut = (values: string[]) => values.slice(0, 50).map((v) => v.slice(0, 100))
  const value: Filters = {
    ...f,
    q: f.q.slice(0, 200),
    labels: cut(f.labels),
    assignees: cut(f.assignees),
    priorities: cut(f.priorities),
    projects: cut(f.projects),
    releases: cut(f.releases),
  }
  return { value, trimmed: true }
}

export function setFilters(next: Filters): void {
  setFiltersSignal(next)
  if (!isEmpty(next)) readAll()
  if (saveTimer !== undefined) clearTimeout(saveTimer)
  const name = kept('filters')
  saveTimer = setTimeout(() => {
    saveTimer = undefined
    const { value, trimmed } = saveable(next)
    if (trimmed) toast('These filters are too long to keep on this device; a shorter version is kept')
    iii.storage
      .set(name, value as never)
      .catch((err: unknown) => toast(`Couldn't keep the filters: ${readable(err)}`, 'error'))
  }, 500)
}

/** The board on screen and its filters, as they were left on this device. */
export async function restore(): Promise<void> {
  const board = await iii.storage.get('board').catch(() => null)
  if (board === 'team') lookAt('team')
  await restoreFilters()
}

async function restoreFilters(): Promise<void> {
  const board = which()
  try {
    const f = coerceFilters(await iii.storage.get(kept('filters')))
    if (which() !== board) return
    if (!isEmpty(f)) setFiltersSignal(f)
  } catch {
    // Nothing kept: none.
  }
}

// ── Lookups ─────────────────────────────────────────────────────────────────

export const agentOf = (id: string | null | undefined) => (id ? agents().find((a) => a.id === id) : undefined)
export const nameOf = (id: string) => agentOf(id)?.name ?? (id === 'user' ? 'You' : id)
/** Who wrote or holds something: "Tech Lead · Ana" for an agent of somebody else's, for two can have one. */
export const signed = (id: string, owner?: string | null) =>
  owner && owner !== 'user' && owner !== id ? `${nameOf(id)} · ${nameOf(owner)}` : nameOf(id)
/** The glyph of whoever holds a ticket. */
export const holderIcon = (id: string | null) =>
  !id ? 'circle-dashed' : id === 'user' || agentOf(id)?.person ? 'user-round' : 'bot'
export const boardRows = () => allRows(lanes())
export const projectOf = (id: string | null | undefined) => (id ? projects().find((p) => p.id === id) : undefined)
