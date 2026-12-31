/**
 * The recordings of tabs: those being made, by tab, with who makes each, and
 * those that the worker has. Agents record too, and other people's devices:
 * what is known here is the worker's list, read again on every change of one.
 */

import { batch, createSignal, createStore, iii, reconcile, unwrap } from '@iii-dev/native-ui'
import { isBlank, tabTitle } from './address'
import { browser, EVENT, listen, type Recording } from './api'
import { readable } from './format'
import { type OpenTab, selected, sessionOf, since } from './state'

/** What didn't work of a recording, until it is put aside. */
export interface Fault {
  /** `ffmpeg`: the worker's machine lacks what makes a video. */
  of: 'ffmpeg' | 'start' | 'stop'
  detail: string
}

/** What a tab shows of being recorded. */
export interface Film {
  /** The one being made. */
  rec?: Recording
  /** When it began, by this device's clock: the worker's may be another. */
  since?: number
  busy?: 'starting' | 'stopping'
  fault?: Fault
}

const [films, setFilms] = createStore<Record<string, Film>>({})
/** Every recording there is, the newest first; null until the first read. */
const [recordings, setRecordings] = createSignal<readonly Recording[] | null>(null)
const [recordingsError, setRecordingsError] = createSignal<string | null>(null)

export { recordings, recordingsError }

export const faultOf = (tab: string): Fault | undefined => films[tab]?.fault

/** Tab `tab` being recorded, or about to be; undefined while it is not. */
export function filmOf(tab: string): Film | undefined {
  const film = films[tab]
  return film?.rec || film?.busy ? film : undefined
}

const change = (tab: string, now: Film) => setFilms(tab, reconcile({ ...unwrap(films)[tab], ...now }))

// ── Who ─────────────────────────────────────────────────────────────────────

/** The recordings that this device began: a worker from before `by` can't tell them from another's. */
const [mine, setMine] = createSignal<readonly string[]>([])
const MINE = 'recordings'
const MOST_MINE = 200

iii.storage.get<string[]>(MINE).then(
  (kept) => {
    if (Array.isArray(kept)) setMine((now) => [...now, ...kept.filter((id) => !now.includes(id))])
  },
  () => {},
)

function remember(id: string): void {
  setMine((now) => [id, ...now].slice(0, MOST_MINE))
  iii.storage.set(MINE, [...mine()]).catch(() => {})
}

/** `you`, a conversation's name, what the caller called itself; null: nobody said. */
export function whoOf(rec: Recording): string | null {
  if (rec.by) return rec.by.kind === 'person' ? 'you' : (rec.by.conversation?.name ?? 'an agent')
  return mine().includes(rec.id) ? 'you' : (rec.words ?? null)
}

export const isYours = (rec: Recording): boolean => whoOf(rec) === 'you'

/** `Recorded by Checkout redesign`. */
export const byWhom = (rec: Recording): string => {
  const who = whoOf(rec)
  return who ? `Recorded by ${who}` : 'Recorded'
}

/**
 * What of the page goes in besides its picture. A person's touches are not in
 * an agent's recording while the page is theirs: they may be typing a code.
 */
export function goesIn(rec: Recording): string {
  if (!rec.taps) return 'No sound'
  const holder = sessionOf(rec.tab)?.holder?.kind
  const yours = holder === 'person' || holder === 'asked'
  return rec.by?.kind === 'agent' && yours ? "Your taps aren't drawn" : 'Taps are drawn'
}

/** What it is a recording of. */
export const nameOf = (rec: Recording): string =>
  rec.incognito
    ? 'An incognito tab'
    : isBlank(rec.url ?? '') && !rec.title
      ? 'A blank page'
      : tabTitle(rec.title, rec.url)

// ── The worker's list ───────────────────────────────────────────────────────

/** Recordings whose end is no news: this app stops them. */
const stopping = new Set<string>()
let reading: Promise<void> | null = null
let again = false
/** Counts what was heard or done: a read that began before the last of it says how it was. */
let news = 0

/** Reads the list; over once what it was when this was called is known. */
export function readRecordings(): Promise<void> {
  news++
  again = true
  reading ??= read().finally(() => {
    reading = null
  })
  return reading
}

async function read(): Promise<void> {
  try {
    while (again) {
      again = false
      const began = news
      const list = await browser.recordings()
      if (began === news) apply(list)
    }
    setRecordingsError(null)
  } catch (err) {
    setRecordingsError(readable(err))
  }
}

/** A read later than another by less than this is as late as its answer: the clock doesn't jump for it. */
const JITTER_MS = 900

function apply(list: Recording[]): void {
  const now = Date.now()
  const running = new Map(list.filter((r) => r.state === 'recording').map((r) => [r.tab, r]))
  const over: Recording[] = []
  batch(() => {
    for (const [tab, film] of Object.entries(unwrap(films))) {
      if (!film?.rec || running.get(tab)?.id === film.rec.id) continue
      over.push(film.rec)
      change(tab, { rec: undefined, since: undefined })
    }
    for (const [tab, rec] of running) {
      const was = unwrap(films)[tab]
      const began = now - rec.ms
      const same = was?.rec?.id === rec.id && was.since !== undefined && Math.abs(was.since - began) < JITTER_MS
      change(tab, { rec, since: same ? was.since : began, fault: undefined })
    }
    setRecordings(list)
  })
  for (const rec of over)
    if (!stopping.has(rec.id) && isYours(rec))
      ended(
        rec,
        list.find((r) => r.id === rec.id),
      )
}

/** One of the person's ended without them: its tab was closed, went to sleep, or somebody stopped it. */
function ended(was: Recording, now: Recording | undefined): void {
  if (!iii.env.visible) return
  if (!now) iii.ui.toast(`The recording of ${nameOf(was)} ended, and nothing of it was kept`, 'error')
  else offer(`The recording of ${nameOf(was)} ended`, was.id)
}

function offer(text: string, id: string): void {
  if (!since(3)) iii.ui.toast(`${text}. It is in Recordings`)
  else
    iii.ui.toast(text, { action: 'See it' }).then(
      (see) => see && show(id),
      () => {},
    )
}

/** Hears of every recording, then reads; what it gives stops that. */
export function followRecordings(): () => void {
  const off = listen<object>(EVENT.recording, {}, () => void readRecordings())
  let bound = true
  void off.ready.then(() => {
    if (bound) void readRecordings()
  })
  return () => {
    bound = false
    off()
  }
}

// ── What a person does ──────────────────────────────────────────────────────

export const show = (id: string): Promise<unknown> => iii.nav.push('recording', { id })

export async function record(tab: OpenTab): Promise<void> {
  if (filmOf(tab.id) || tab.closed()) return
  change(tab.id, { busy: 'starting', fault: undefined })
  try {
    const r = await browser.record(tab.id)
    if (typeof r?.recording_id === 'string') remember(r.recording_id)
    await readRecordings()
  } catch (err) {
    await readRecordings()
    // Somebody was first, or it began and the answer got lost.
    if (unwrap(films)[tab.id]?.rec) iii.ui.toast(readable(err), 'error')
    else {
      const able = await browser.doctor().then(
        (d) => d?.recording_available !== false,
        () => true,
      )
      change(tab.id, { fault: { of: able ? 'start' : 'ffmpeg', detail: readable(err) } })
    }
  } finally {
    change(tab.id, { busy: undefined })
  }
}

/** Stops the recording of tab `id`, and shows it unless `quiet`: where it is seen already. */
export async function stopRecording(id: string, quiet = false): Promise<void> {
  const film = unwrap(films)[id]
  const rec = film?.rec
  if (!rec || film.busy) return
  if (!isYours(rec)) {
    const who = whoOf(rec)
    const ok = await iii.ui.confirm({
      title: 'Stop this recording?',
      message: `It was begun ${who ? `by ${who}` : 'elsewhere'}. What there is of it is kept.`,
      confirm: 'Stop it',
    })
    if (!ok) return
    // It may have ended while that was asked, and another begun.
    await readRecordings()
    if (unwrap(films)[id]?.rec?.id !== rec.id || unwrap(films)[id]?.busy) return
  }
  change(id, { busy: 'stopping' })
  stopping.add(rec.id)
  const here = selected()
  try {
    await browser.stopRecording(id)
    await readRecordings()
    if (!quiet) done(rec, here)
  } catch (err) {
    await readRecordings()
    const now = recordings()?.find((r) => r.id === rec.id)
    // Cut short, it is there all the same, and says why.
    if (now && now.state !== 'recording') quiet || done(rec, here)
    else if (now) iii.ui.toast(readable(err), 'error')
    else change(id, { fault: { of: 'stop', detail: readable(err) } })
  } finally {
    stopping.delete(rec.id)
    change(id, { busy: undefined })
  }
}

/** It is there to be seen: where the person still is, else when they say so. */
function done(rec: Recording, here: string | null): void {
  if (!iii.env.visible) return
  if (selected() === here) void show(rec.id)
  else offer('The recording is ready', rec.id)
}

export const dismissFault = (tab: string): void => change(tab, { fault: undefined })
