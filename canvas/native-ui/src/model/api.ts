/**
 * What the canvas worker answers, checked entry by entry: an entry that is not
 * what it should be is left out and the others stay, so a newer or an older
 * worker never empties a screen. A picture and a page go on to the host as the
 * worker sent them.
 */

import type { BoardFile, HostFile, JsonObject } from '@iii-dev/native-ui'
import type { Clock } from './time'

export type Json = Record<string, unknown>

export const obj = (v: unknown): Json | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Json) : null)
export const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
export const str = (v: unknown): string | null => (typeof v === 'string' && v ? v : null)
export const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
const among = <T extends string>(v: unknown, of: readonly T[]): T | null => (of.includes(v as T) ? (v as T) : null)
export const each = <T>(v: unknown, read: (entry: Json) => T | null): T[] =>
  list(v).flatMap((entry) => {
    const o = obj(entry)
    const one = o && read(o)
    return one ? [one] : []
  })
const strs = (v: unknown): string[] => list(v).filter((s): s is string => typeof s === 'string' && s !== '')

// ── Files ───────────────────────────────────────────────────────────────────

export function readFile(v: unknown): HostFile | null {
  const o = obj(v)
  const fn = str(o?.fn)
  if (!o || !fn) return null
  const key = str(o.key)
  return { fn, payload: (obj(o.payload) ?? {}) as JsonObject, ...(key ? { key } : {}) }
}

/** How often the engine said that it can make pictures from now on. */
let came = 0
/**
 * The app asks once for a file, and keeps that it failed for as long as its key is the same: what is read after this
 * has other keys, and the pictures that failed for want of a browser are asked for again.
 */
export const picturesCame = (): void => {
  came++
}

/** One picture at growing widths. */
const readFiles = (v: unknown): BoardFile[] =>
  each(v, (f) => {
    const file = readFile(f)
    const w = num(f.w)
    if (!file || !w) return null
    return { ...file, ...(came && file.key ? { key: `${file.key}+${came}` } : {}), w }
  }).sort((a, b) => a.w - b.w)

// ── Boards ──────────────────────────────────────────────────────────────────

export interface Rect {
  x: number
  y: number
  w: number
  h: number
}

function readRect(o: Json): Rect | null {
  const [x, y, w, h] = [num(o.x), num(o.y), num(o.w), num(o.h)]
  return x === null || y === null || !w || !h || w < 0 || h < 0 ? null : { x, y, w, h }
}

/** A screen in the library: its place, and its smallest picture. */
export interface SmallBoard extends Rect {
  id: string
  title: string
  drawn: boolean
  files: readonly BoardFile[]
}

export type BoardState = 'planned' | 'drawing' | 'ready'
export type What = 'new' | 'changed' | 'gone' | 'moved'
const WHATS: readonly What[] = ['new', 'changed', 'gone', 'moved']

/** A screen of an open canvas. */
export interface BoardView extends Rect {
  id: string
  /** Over its picture. */
  title: string
  /** Where its picture isn't seen: `Booked, phone`, when another one has the same title. */
  name: string
  /** A page that can be played; else a picture. */
  live: boolean
  state: BoardState
  section: string | null
  version: string | null
  files: readonly BoardFile[]
  page: HostFile | null
  links: readonly { href: string; board: string }[]
  change: What | null
  /** Why its file can't be shown. */
  trouble: string | null
}

export interface Section {
  id: string
  title: string
  x: number
  y: number
}

// ── Rounds and notes ────────────────────────────────────────────────────────

export type RoundKind = 'notes' | 'asked' | 'conversation' | 'brought'
export type RoundStatus = 'sent' | 'drawing' | 'done' | 'stopped'
export type StepState = 'waiting' | 'drawing' | 'done'

export interface Round {
  round: number
  kind: RoundKind
  status: RoundStatus
  title: string
  about: string | null
  summary: string | null
  notes: number
  answered: number
  steps: readonly { board: string; state: StepState }[]
  changed: readonly { board: string; what: What }[]
  /** How many screens it changed: `changed` names the first ones. */
  changes: number
  createdAt: number
  doneAt: number | null
  /** No answer came for long enough to say so. */
  stuck: boolean
  /** Since when its agent is busy with something else, when that is why. */
  busySince: number | null
}

export type NoteState = 'draft' | 'waiting' | 'doing' | 'done' | 'asked' | 'not_answered'
const NOTES: readonly NoteState[] = ['draft', 'waiting', 'doing', 'done', 'asked', 'not_answered']

export interface Note {
  id: string
  n: number
  state: NoteState
  board: string | null
  boardTitle: string | null
  /** Fractions of its screen; null: about the whole canvas, or a whole screen. */
  x: number | null
  y: number | null
  words: string
  /** Who wrote it, when it isn't the person at this engine. */
  by: string | null
  replyTo: string | null
  answer: string | null
  /** What the agent asks back. */
  question: string | null
}

export function readRound(v: unknown): Round | null {
  const o = obj(v)
  const round = num(o?.round)
  if (!o || round === null) return null
  return {
    round,
    kind: among(o.kind, ['notes', 'asked', 'conversation', 'brought'] as const) ?? 'notes',
    status: among(o.status, ['sent', 'drawing', 'done', 'stopped'] as const) ?? 'done',
    title: str(o.title) ?? `Round ${round}`,
    about: str(o.about),
    summary: str(o.summary),
    notes: num(o.notes) ?? 0,
    answered: num(o.answered) ?? 0,
    steps: each(o.steps, (s) => {
      const board = str(s.board)
      return board
        ? { board, state: among(s.state, ['waiting', 'drawing', 'done'] as const) ?? ('waiting' as const) }
        : null
    }),
    changed: each(o.changed, (c) => {
      const board = str(c.board)
      const what = among(c.what, WHATS)
      return board && what ? { board, what } : null
    }),
    changes: num(o.changes) ?? list(o.changed).length,
    createdAt: num(o.created_at) ?? 0,
    doneAt: num(o.done_at),
    stuck: o.stuck === true,
    busySince: num(o.busy_since),
  }
}

const readNotes = (v: unknown): Note[] => each(v, readNote)

export function readNote(o: Json): Note | null {
  const id = str(o.id)
  const words = str(o.words)
  if (!id || !words) return null
  return {
    id,
    n: num(o.n) ?? 0,
    state: among(o.state, NOTES) ?? 'draft',
    board: str(o.board),
    boardTitle: str(o.board_title),
    x: num(o.x),
    y: num(o.y),
    words,
    by: str(obj(o.by)?.name),
    replyTo: str(o.reply_to),
    answer: str(obj(o.answer)?.text),
    question: str(obj(o.question)?.text),
  }
}

// ── A canvas ────────────────────────────────────────────────────────────────

/** The conversation that hears the notes. */
export interface Agent {
  session: string
  title: string | null
  /** "Claude Code". */
  harness: string | null
}

export function readAgent(v: unknown): Agent | null {
  const o = obj(v)
  const session = str(o?.session_id)
  if (!session) return null
  return { session, title: str(o?.title), harness: str(o?.harness_name) ?? str(o?.harness) }
}

/** What the person hasn't seen. */
export interface News {
  rounds: number
  /** The last of them. */
  round: number
  boards: number
  questions: number
}

function readNews(v: unknown): News | null {
  const o = obj(v)
  const round = num(o?.round)
  if (round === null) return null
  return { round, rounds: num(o?.rounds) ?? 1, boards: num(o?.boards) ?? 0, questions: num(o?.questions) ?? 0 }
}

export interface Head {
  id: string
  title: string
  project: string | null
  tags: readonly string[]
  agent: Agent | null
  archived: boolean
  createdAt: number
  updatedAt: number
  folder: string
}

function readHead(v: unknown): Head | null {
  const o = obj(v)
  const id = str(o?.canvas_id)
  if (!o || !id) return null
  return {
    id,
    title: str(o.title) ?? 'Untitled',
    project: str(o.project),
    tags: strs(o.tags),
    agent: readAgent(o.agent),
    archived: o.archived === true,
    createdAt: num(o.created_at) ?? 0,
    updatedAt: num(o.updated_at) ?? 0,
    folder: str(o.folder) ?? '',
  }
}

/** A canvas of the library. */
export interface Canvas extends Head {
  /** How many screens it has; `boards` are the first ones. */
  count: number
  boards: readonly SmallBoard[]
  drafts: number
  /** Being drawn, or sent and not read yet. */
  open: Round | null
  last: Round | null
  news: News | null
}

export interface Count {
  name: string
  canvases: number
}

export interface Listing {
  canvases: readonly Canvas[]
  total: number
  archived: number
  projects: readonly Count[]
  tags: readonly Count[]
  /** The next page, while there is one. */
  cursor: string | null
  /** Why there are no pictures of the screens now. */
  noPictures: NoPictures | null
  /** The engine can't write: something of it is how it was the last time it could. */
  diskTrouble: boolean
  unreadable: readonly { folder: string; why: string }[]
  clock: Clock | null
}

export interface NoPictures {
  code: string
  why: string
}

function readNoPictures(v: unknown): NoPictures | null {
  const o = obj(v)
  return o ? { code: str(o.code) ?? '', why: str(o.why) ?? '' } : null
}

/** What makes the pictures, and how far it is on its way. */
export interface Pictures {
  state: 'ready' | 'installing' | 'missing' | 'off'
  /** 0 to 1; null: nobody can say. */
  progress: number | null
  why: string | null
}

export function readPictures(v: unknown): Pictures {
  const o = obj(v)
  const state = among(o?.state, ['ready', 'installing', 'missing', 'off'] as const) ?? 'off'
  return { state, progress: num(o?.progress), why: str(o?.why) }
}

export function readClock(v: unknown): Clock | null {
  const o = obj(v)
  const offsets = each(o?.offsets, (e) => {
    const from = num(e.from)
    const seconds = num(e.seconds)
    return from === null || seconds === null ? null : { from, seconds }
  })
  const now = num(o?.now)
  return now === null || !offsets.length ? null : { timezone: str(o?.timezone) ?? 'UTC', now, offsets }
}

const readCounts = (v: unknown): Count[] =>
  each(v, (c) => {
    const name = str(c.name)
    return name ? { name, canvases: num(c.canvases) ?? 0 } : null
  })

export function readListing(v: unknown): Listing {
  const o = obj(v)
  const canvases = each(o?.canvases, (c): Canvas | null => {
    const head = readHead(c)
    if (!head) return null
    const boards = each(c.boards, (b): SmallBoard | null => {
      const rect = readRect(b)
      const id = str(b.id)
      return rect && id
        ? { ...rect, id, title: str(b.title) ?? id, drawn: b.drawn === true, files: readFiles(b.files) }
        : null
    })
    return {
      ...head,
      boards,
      count: num(c.board_count) ?? boards.length,
      drafts: num(c.drafts) ?? 0,
      open: readRound(c.open),
      last: readRound(c.last),
      news: readNews(c.news),
    }
  })
  return {
    canvases,
    total: num(o?.total) ?? canvases.length,
    archived: num(o?.archived) ?? 0,
    projects: readCounts(o?.projects),
    tags: readCounts(o?.tags),
    cursor: str(o?.cursor),
    noPictures: readNoPictures(o?.no_pictures),
    diskTrouble: list(o?.canvases).some((c) => str(obj(c)?.disk_trouble) !== null),
    unreadable: each(o?.unreadable, (u) => {
      const folder = str(u.folder)
      return folder ? { folder, why: str(u.why) ?? '' } : null
    }),
    clock: readClock(o?.clock),
  }
}

export interface OpenRound {
  round: Round
  notes: readonly Note[]
}

function readOpen(v: unknown): OpenRound | null {
  const o = obj(v)
  const round = readRound(o?.round)
  return round && { round, notes: readNotes(o?.notes) }
}

/** An open canvas, as it is now or as it was after a round. */
export interface Drawing {
  head: Head
  boards: readonly BoardView[]
  sections: readonly Section[]
  /** Not sent yet. */
  drafts: readonly Note[]
  drawing: OpenRound | null
  waiting: OpenRound | null
  /** The newest first. */
  rounds: readonly Round[]
  moreRounds: boolean
  shown: number | null
  news: News | null
  noPictures: NoPictures | null
  /** The engine can't write: this is how it was the last time it could. */
  diskTrouble: boolean
  clock: Clock | null
}

const kindOf = (w: number): string => (w < 600 ? 'phone' : w < 1200 ? 'tablet' : 'computer')

/** The same screens, each with a name that no other one of them has. */
export function toldApart<T extends { title: string; w: number }>(boards: readonly T[]): (T & { name: string })[] {
  const [titles, names] = [new Map<string, number>(), new Map<string, number>()]
  /** How many there were with this one. */
  const nth = (all: Map<string, number>, what: string): number => {
    all.set(what, (all.get(what) ?? 0) + 1)
    return all.get(what) as number
  }
  for (const b of boards) nth(titles, b.title)
  return boards.map((b) => {
    if (titles.get(b.title) === 1) return { ...b, name: b.title }
    const name = `${b.title}, ${kindOf(b.w)}`
    const n = nth(names, name)
    return { ...b, name: n > 1 ? `${name} ${n}` : name }
  })
}

/** A note says which screen it is on by the name that tells it apart. */
const calledSo = (notes: readonly Note[], names: ReadonlyMap<string, string>): Note[] =>
  notes.map((note) => ({ ...note, boardTitle: names.get(note.board ?? '') ?? note.boardTitle }))

/** Throws when the answer has no canvas in it: then there is nothing to show. */
export function readDrawing(v: unknown): Drawing {
  const o = obj(v)
  const head = readHead(o?.canvas)
  if (!o || !head) throw new Error('the worker answered something else')
  const boards = toldApart(
    each(o.boards, (b): Omit<BoardView, 'name'> | null => {
      const rect = readRect(b)
      const id = str(b.id)
      if (!rect || !id) return null
      return {
        ...rect,
        id,
        title: str(b.title) ?? id,
        live: b.kind === 'live',
        state: among(b.state, ['planned', 'drawing', 'ready'] as const) ?? 'ready',
        section: str(b.section),
        version: str(b.version),
        files: readFiles(b.files),
        page: readFile(b.page),
        links: each(b.links, (l) => {
          const href = str(l.href)
          const board = str(l.board)
          return href && board ? { href, board } : null
        }),
        change: among(b.change, WHATS),
        trouble: str(b.trouble),
      }
    }),
  )
  const names = new Map(boards.map((b) => [b.id, b.name]))
  const underWay = (v: unknown): OpenRound | null => {
    const open = readOpen(v)
    return open && { ...open, notes: calledSo(open.notes, names) }
  }
  return {
    head,
    boards,
    sections: each(o.sections, (s) => {
      const id = str(s.id)
      const x = num(s.x)
      const y = num(s.y)
      return id && x !== null && y !== null ? { id, title: str(s.title) ?? '', x, y } : null
    }),
    drafts: calledSo(readNotes(o.notes), names),
    drawing: underWay(o.drawing),
    waiting: underWay(o.waiting),
    rounds: each(o.rounds, readRound),
    moreRounds: o.more_rounds === true,
    shown: num(o.shown),
    news: readNews(o.news),
    noPictures: readNoPictures(o.no_pictures),
    diskTrouble: str(o.disk_trouble) !== null,
    clock: readClock(o.clock),
  }
}

// ── A round, screen by screen ───────────────────────────────────────────────

export interface Side {
  files: readonly BoardFile[]
  w: number
  h: number
}

/** A screen a round changed: before it and after it. */
export interface Changed {
  board: string
  title: string
  /** As `BoardView.name`, among the ones of its round. */
  name: string
  what: What
  before: Side | null
  after: Side | null
}

export interface RoundView {
  round: Round
  notes: readonly Note[]
  boards: readonly Changed[]
  /** Its pictures were thrown away to save room: it can't be brought back. */
  dropped: boolean
  diskTrouble: boolean
}

function readSide(v: unknown): Side | null {
  const o = obj(v)
  const [w, h] = [num(o?.w), num(o?.h)]
  return w && h ? { files: readFiles(o?.files), w, h } : null
}

/** Rounds whose files nobody can read, by their numbers. */
export const readUnreadable = (v: unknown): number[] => each(obj(v)?.unreadable, (r) => num(r.round))

export function readRoundView(v: unknown): RoundView {
  const o = obj(v)
  const round = readRound(o)
  if (!round) throw new Error('the worker answered something else')
  const boards = toldApart(
    each(o?.boards, (b) => {
      const board = str(b.board)
      if (!board) return null
      const [before, after] = [readSide(b.before), readSide(b.after)]
      return {
        board,
        title: str(b.title) ?? board,
        what: among(b.what, WHATS) ?? ('changed' as const),
        before,
        after,
        w: (after ?? before)?.w ?? 0,
      }
    }),
  )
  return {
    round,
    notes: readNotes(o?.items),
    boards,
    dropped: o?.dropped === true,
    diskTrouble: str(o?.disk_trouble) !== null,
  }
}

// ── Words on the screens ────────────────────────────────────────────────────

export interface FoundBoard {
  board: string
  title: string
  excerpt: string
  files: readonly BoardFile[]
  w: number
  h: number
}

export interface Found {
  canvases: readonly {
    id: string
    title: string
    project: string | null
    archived: boolean
    boards: readonly FoundBoard[]
  }[]
  /** Screens with the words, also the ones left out. */
  count: number
  more: boolean
}

export function readFound(v: unknown): Found {
  const o = obj(v)
  const canvases = each(o?.canvases, (c) => {
    const id = str(c.canvas_id)
    if (!id) return null
    return {
      id,
      title: str(c.title) ?? 'Untitled',
      project: str(c.project),
      archived: c.archived === true,
      boards: each(c.boards, (b) => {
        const board = str(b.board)
        if (!board) return null
        return {
          board,
          title: str(b.title) ?? board,
          excerpt: str(b.excerpt) ?? '',
          files: readFiles(b.files),
          w: num(b.w) || 390,
          h: num(b.h) || 844,
        }
      }),
    }
  })
  return {
    canvases,
    count: num(o?.found) ?? canvases.reduce((n, c) => n + c.boards.length, 0),
    more: o?.more === true,
  }
}

// ── Answers to what a person does ───────────────────────────────────────────

/** What became of the notes sent. */
export interface Sent {
  round: number
  count: number
  /** There was nothing to send: these went a moment ago. */
  nothingNew: boolean
  /** The agent is still drawing the round before: this one is next. */
  next: boolean
  /** A conversation hears of them. */
  reaches: boolean
}

export function readSent(v: unknown): Sent {
  const o = obj(v)
  return {
    round: num(o?.round) ?? 0,
    count: num(o?.count) ?? 0,
    nothingNew: o?.nothing_new === true,
    next: o?.next === true,
    reaches: o?.reaches === true,
  }
}

/** The files an export made. */
/** A file made to go out. */
export interface Exported {
  file: HostFile
  name: string
}

export const readExport = (v: unknown): Exported[] =>
  each(obj(v)?.files, (f) => {
    const file = readFile(f.file)
    const name = str(f.name)
    return file && name ? { file, name } : null
  })

/** Which canvas an event is about, and what of it changed. */
export function readChange(v: unknown): { id: string; what: string } | null {
  const o = obj(v)
  const id = str(o?.canvas_id)
  return id ? { id, what: str(o?.what) ?? '' } : null
}
