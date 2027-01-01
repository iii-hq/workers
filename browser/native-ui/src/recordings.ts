/**
 * The recordings of tabs: those being made, by tab, with who makes each, and
 * those that the worker has. Agents record too, and other people's devices:
 * what is known here is the worker's list, read again on every change of one.
 */

import { batch, createSignal, createStore, IiiError, iii, reconcile, unwrap } from '@iii-dev/native-ui'
import { isBlank, tabTitle } from './address'
import { browser, EVENT, listen, type Recording, recordingOf } from './api'
import { oneLine, readable, short } from './format'
import { goTo, type OpenTab, sessionOf, since, stay } from './state'

/** What didn't work of a recording, until it is put aside. */
export interface Fault {
  /** `ffmpeg`: the worker's machine lacks what makes a video. `unsure`: whether it began, nobody could say. */
  of: 'ffmpeg' | 'start' | 'unsure' | 'stop'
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

/** The recordings that this device began: a worker without `started_by` can't tell them from another's. */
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

/**
 * Whether a person began it, as the worker says, or this device, where the
 * worker can't. Never by a name or by the caller's words: either may be `you`.
 */
export const isYours = (rec: Recording): boolean => (rec.by ? rec.by.kind === 'person' : mine().includes(rec.id))

/** `you`, a conversation's name, what the caller called itself; null: nobody said. */
export function whoOf(rec: Recording): string | null {
  if (isYours(rec)) return 'you'
  return rec.by ? (rec.by.conversation?.name ?? 'an agent') : (rec.words ?? null)
}

/** `Recorded by Checkout redesign`. */
export const byWhom = (rec: Recording): string => {
  const who = whoOf(rec)
  return who ? `Recorded by ${who}` : 'Recorded'
}

/**
 * What of the page goes in besides its picture. A person's touches are never
 * in a recording that an agent began: they may be typing a code.
 */
export function goesIn(rec: Recording): string {
  if (!rec.taps) return 'No sound'
  return rec.by?.kind === 'person' ? 'Taps are drawn' : "The agent's taps are drawn"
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
/** How many reads were made, and which of them was the last that a list came of. */
let reads = 0
let answered = 0

/**
 * Reads the list, one read at a time, and gives it as a read since this was
 * called found it. Null: every such read failed. Then a recording that isn't in
 * {@link recordings} may be there all the same: only a list from here says that
 * one is gone.
 */
export async function readRecordings(): Promise<readonly Recording[] | null> {
  const before = reads
  again = true
  reading ??= read()
  await reading
  return answered > before ? recordings() : null
}

async function read(): Promise<void> {
  while (again) {
    again = false
    const one = ++reads
    try {
      apply(await browser.recordings())
      answered = one
      setRecordingsError(null)
    } catch (err) {
      setRecordingsError(readable(err))
    }
  }
  // Here and not once this is over: who asks in between would wait for a read that nobody makes.
  reading = null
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
  const why = brokenOf(now)
  if (!now) iii.ui.toast(`The recording of ${nameOf(was)} ended, and nothing of it was kept`, 'error')
  else if (why) offer(`The recording of ${nameOf(was)} isn't whole: ${why}`, was.id, 'error')
  else offer(`The recording of ${nameOf(was)} ended`, was.id)
}

/** Why it is no whole video, in the worker's words, which are ffmpeg's; null: it is one. */
const brokenOf = (now: Recording | undefined): string | null =>
  now?.state === 'recovered' || now?.state === 'unfinished' ? inShort(now.note ?? 'it broke off') : null

/** Words of the worker's, for a notice: its page has all of them, and where in ffmpeg's memory each was said. */
const inShort = (words: string): string =>
  short(oneLine(words).replace(/\[[^[\]]* @ 0x[0-9a-f]+\] /g, ''), 200).replace(/\.$/, '')

function offer(text: string, id: string, kind: 'info' | 'error' = 'info'): void {
  if (!since(3)) iii.ui.toast(`${text}. It is in Recordings`, kind)
  else
    iii.ui.toast(text, { action: 'See it', kind }).then(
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

export const show = (id: string): Promise<unknown> => goTo('recording', { id })

export async function record(tab: OpenTab): Promise<void> {
  if (filmOf(tab.id) || tab.closed()) return
  change(tab.id, { busy: 'starting', fault: undefined })
  try {
    const answer = await browser.record(tab.id)
    const rec = recordingOf({
      ...answer,
      session_id: tab.id,
      state: 'recording',
      title: tab.title(),
      url: tab.url(),
      incognito: sessionOf(tab.id)?.incognito,
      started_ms: Date.now(),
    })
    if (rec) remember(rec.id)
    const list = await readRecordings()
    // The page is being recorded, though the list couldn't be read: the answer is enough for its line and its
    // Stop, until a reading says otherwise. One that was on its way may have told of it, or of its end.
    const isTold = unwrap(films)[tab.id]?.rec || recordings()?.some((r) => r.id === rec?.id)
    if (rec && !list && !isTold) change(tab.id, { rec, since: rec.started })
  } catch (err) {
    const list = await readRecordings()
    const code = err instanceof IiiError ? err.code : null
    // Somebody was first; or it began and only the answer is late, which its line says better.
    if (unwrap(films)[tab.id]?.rec) {
      if (code !== 'timeout') iii.ui.toast(readable(err), 'error')
    } else {
      const able = await browser.doctor().then(
        (d) => d?.recording_available !== false,
        () => true,
      )
      const isUnsure = !list && (code === 'timeout' || code === 'connection_lost')
      // Somebody may have begun one while that was asked.
      if (!unwrap(films)[tab.id]?.rec)
        change(tab.id, { fault: { of: !able ? 'ffmpeg' : isUnsure ? 'unsure' : 'start', detail: readable(err) } })
    }
  } finally {
    change(tab.id, { busy: undefined })
  }
}

/** Whether it is `rec` that is being made of its tab: it may have ended, and another begun. */
export const isMade = (rec: Recording): boolean => unwrap(films)[rec.tab]?.rec?.id === rec.id

/** The recordings whose stop the person is asked about. */
const asked = new Set<string>()

/** Whether `rec`, which is somebody else's, is to be stopped, as the person says. */
async function maybeStop(rec: Recording): Promise<boolean> {
  if (asked.has(rec.id)) return false
  asked.add(rec.id)
  try {
    const who = whoOf(rec)
    const ok = await iii.ui.confirm({
      title: 'Stop this recording?',
      message: `It was begun ${who ? `by ${who}` : 'elsewhere'}. What there is of it is kept.`,
      confirm: 'Stop it',
    })
    if (!ok) return false
    await readRecordings()
    return isMade(rec) && !unwrap(films)[rec.tab]?.busy
  } finally {
    asked.delete(rec.id)
  }
}

/**
 * Stops `rec`, and no other of its tab, and shows it; not from its own page, which
 * says whether it `isSeen` still. One that isn't whole is told in the worker's
 * words. Its page gets them from here where nothing of it was kept.
 */
export async function stopRecording(rec: Recording, isSeen?: () => boolean): Promise<string | null> {
  const id = rec.tab
  if (!isMade(rec)) {
    iii.ui.toast('That recording had ended already')
    return null
  }
  if (unwrap(films)[id]?.busy) return null
  const isHere = stay()
  if (!isYours(rec) && !(await maybeStop(rec))) return null
  change(id, { busy: 'stopping' })
  stopping.add(rec.id)
  try {
    const failed = await browser.stopRecording(id).then(() => null, readable)
    const list = await readRecordings()
    const now = recordings()?.find((r) => r.id === rec.id)
    if (failed === null || (now && now.state !== 'recording')) {
      // It is over, as the worker said, though the list couldn't be read.
      if (!list && isMade(rec)) change(id, { rec: undefined, since: undefined })
      const why = brokenOf(now)
      if (!isSeen) done(rec.id, why, isHere())
      else if (why && !isSeen()) offerBroken(rec.id, why)
    } else if (now || isMade(rec)) iii.ui.toast(failed, 'error')
    else {
      const isAnew = unwrap(films)[id]?.rec !== undefined
      if (!isAnew) change(id, { fault: { of: 'stop', detail: failed } })
      if (isSeen?.()) return failed
      // The line that says so is the tab's, unless it is recorded anew.
      if (iii.env.visible && (isAnew || !isHere()))
        iii.ui.toast(`The recording of ${nameOf(rec)} wasn't saved: ${inShort(failed)}`, 'error')
    }
    return null
  } finally {
    stopping.delete(rec.id)
    change(id, { busy: undefined })
  }
}

/** It is there to be seen, and its page says why it isn't whole: where the person still is, else when they say so. */
function done(id: string, why: string | null, isHere: boolean): void {
  if (!iii.env.visible) return
  if (isHere) void show(id)
  else if (why) offerBroken(id, why)
  else offer('The recording is ready', id)
}

function offerBroken(id: string, why: string): void {
  if (iii.env.visible) offer(`The recording isn't whole: ${why}`, id, 'error')
}

export const dismissFault = (tab: string): void => change(tab, { fault: undefined })
