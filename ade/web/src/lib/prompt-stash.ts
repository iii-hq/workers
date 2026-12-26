/**
 * Prompts put aside for later, each with its files, in this browser.
 *
 * They lie in IndexedDB, which has room for the files as they are, and every
 * change is one transaction: an entry is taken by one tab, never by two, and a
 * stash is confirmed only once it is on the disk. Nothing is ever thrown away
 * to make room.
 *
 * One that is taken stays here under the name of the page that took it, in no
 * list, until that page says that it is safe (`settleStashed`). When the page
 * goes before that, the entry is back in the stash.
 *
 * The database keeps its version for good: raised, an older page that is
 * still open could not read it any more. What changes is `v` of an entry. One
 * that a newer page wrote is listed, and otherwise left alone.
 */
import { useEffect, useSyncExternalStore } from 'react'
import { errText } from '@/lib/errors'
import { mintId } from '@/lib/session-id'

export const MAX_STASHED = 100
const VERSION = 1
const NAME = 'iii-prompt-stash'
const STORE = 'entries'

export interface StashedFile {
  name: string
  type: string
  /** Where its chip sits in the words. */
  offset?: number
  data: Blob
}

export interface StashedPrompt {
  v: number
  id: string
  at: number
  text: string
  files: StashedFile[]
  /** The page that took it (`PAGE`). */
  taken?: string
}

/** What the list knows; `readable` is false for one of a newer page. */
export interface StashRow {
  id: string
  at: number
  text: string
  files: { name: string; type: string }[]
  readable: boolean
}

export type StashList =
  | { state: 'reading'; rows: readonly StashRow[] }
  | { state: 'ready'; rows: readonly StashRow[] }
  /** The browser keeps nothing here (a private window, say). */
  | { state: 'refused'; rows: readonly StashRow[]; reason: string }

export class StashFullError extends Error {
  constructor() {
    super(`The stash is full: ${MAX_STASHED} prompts. Restore or delete one.`)
  }
}

/** Resolves once it is stored; until then the words are the composer's. */
export async function stashPrompt(
  text: string,
  files: StashedFile[],
): Promise<void> {
  const entry: StashedPrompt = {
    v: VERSION,
    id: mintId('stash-'),
    at: Date.now(),
    text,
    files,
  }
  await change((store, fail) => {
    const count = store.count()
    count.onsuccess = () => {
      if (count.result >= MAX_STASHED) fail(new StashFullError())
      else store.add(entry)
    }
  })
}

/** Take one out; null when it is gone: restored or deleted in another tab. */
export async function takeStashed(id: string): Promise<StashedPrompt | null> {
  let got: StashedPrompt | null = null
  await change((store) => {
    const found = store.get(id)
    found.onsuccess = () => {
      const entry = found.result as StashedPrompt | undefined
      if (!entry || entry.v > VERSION) return
      if (entry.taken && !gonePages.has(entry.taken)) return
      got = entry
      store.put({ ...entry, taken: PAGE })
    }
  })
  return got
}

/** What this page took is safe elsewhere, or was deleted for good. */
export function settleStashed(id: string): Promise<void> {
  return change((store) => {
    const found = store.get(id)
    found.onsuccess = () => {
      // Slow to answer, it may have lost it to another page.
      if ((found.result as StashedPrompt | undefined)?.taken === PAGE)
        store.delete(id)
    }
  })
}

/** Prompts that are back in a chat's box, by chat, until that is saved. */
const unsaved = new Map<string, Set<string>>()

export function keepUntilSaved(chatId: string, id: string): void {
  unsaved.set(chatId, (unsaved.get(chatId) ?? new Set()).add(id))
}

/** The chat's draft is saved, words and files, or sent, or emptied. */
export function settleStashedIn(
  chatId: string,
  /** Asked only when the stash still has something of this chat's. */
  isSaved: () => boolean = () => true,
): void {
  const ids = unsaved.get(chatId)
  if (!ids || !isSaved()) return
  unsaved.delete(chatId)
  for (const id of ids) void settleStashed(id).catch(() => undefined)
}

/** Back where it was, for a deletion that is undone or a restore that failed. */
export function putBackStashed(entry: StashedPrompt): Promise<void> {
  return change((store) => void store.put({ ...entry, taken: undefined }))
}

/* ── which pages are there ──────────────────────────────────────────── */

const PAGE = mintId('page-')
/** How long a page has to answer before what it took is free again. */
const ANSWER_MS = 1_000
const gonePages = new Set<string>()
const askedPages = new Set<string>()
type PageMessage = 'changed' | { ask: string } | { here: string }

/** Web Locks would say it better, but only on https; this works everywhere.
    Opened once and kept: a page answers for what it took. */
let opened: BroadcastChannel | undefined
function channel(): BroadcastChannel | undefined {
  if (opened || typeof BroadcastChannel === 'undefined') return opened
  opened = new BroadcastChannel(NAME)
  opened.onmessage = ({ data }: MessageEvent<PageMessage>) => {
    if (data === 'changed') return void read()
    if ('here' in data) {
      askedPages.delete(data.here)
      // It was only slow: what it took is its own again.
      if (gonePages.delete(data.here)) void read()
    } else if (data.ask === PAGE) tell({ here: PAGE })
  }
  return opened
}
const tell = (message: PageMessage) => channel()?.postMessage(message)

/** Ask a page that took something whether it is still there. */
function askFor(page: string): void {
  if (page === PAGE || askedPages.has(page) || gonePages.has(page)) return
  askedPages.add(page)
  tell({ ask: page })
  setTimeout(() => {
    if (!askedPages.delete(page)) return
    gonePages.add(page)
    void read()
  }, ANSWER_MS)
}

/* ── the list ───────────────────────────────────────────────────────── */

let list: StashList = { state: 'reading', rows: [] }
const listeners = new Set<() => void>()

function show(next: StashList): void {
  list = next
  for (const listener of listeners) listener()
}

// Reads can overlap; only the one begun last counts.
let reads = 0
async function read(): Promise<void> {
  const mine = ++reads
  try {
    const entries = await inStore<StashedPrompt[]>(
      'readonly',
      (store, done) => {
        const all = store.getAll()
        all.onsuccess = () => done(all.result)
      },
    )
    if (mine !== reads) return
    const free = entries.filter(({ taken }) => {
      if (!taken || gonePages.has(taken)) return true
      askFor(taken)
      return false
    })
    const rows = free.map(rowOf).sort((a, b) => b.at - a.at)
    show({ state: 'ready', rows })
  } catch (err) {
    if (mine === reads)
      show({ state: 'refused', rows: [], reason: errText(err) })
  }
}

function rowOf(entry: StashedPrompt): StashRow {
  const readable = entry.v <= VERSION
  return {
    id: entry.id,
    at: entry.at,
    text: readable ? entry.text : '',
    files: readable
      ? entry.files.map(({ name, type }) => ({ name, type }))
      : [],
    readable,
  }
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  channel()
  if (listeners.size === 1)
    document.addEventListener('visibilitychange', refreshStash)
  return () => {
    listeners.delete(listener)
    if (listeners.size === 0)
      document.removeEventListener('visibilitychange', refreshStash)
  }
}

/** Read again: a page that took something may have gone without a word. */
export function refreshStash(): void {
  void read()
}

const current = () => list

export function usePromptStash(): StashList {
  const shown = useSyncExternalStore(subscribe, current, current)
  useEffect(() => void read(), [])
  return shown
}

/* ── the database ───────────────────────────────────────────────────── */

async function change(
  work: (store: IDBObjectStore, fail: (why: Error) => void) => void,
): Promise<void> {
  await inStore<void>('readwrite', (store, _done, fail) => work(store, fail))
  tell('changed')
  await read()
}

/** Resolves when the transaction is through, with what `done` was given. */
async function inStore<T>(
  mode: IDBTransactionMode,
  work: (
    store: IDBObjectStore,
    done: (result: T) => void,
    fail: (why: Error) => void,
  ) => void,
): Promise<T> {
  const database = await open()
  try {
    return await new Promise<T>((resolve, reject) => {
      // On the disk before the composer lets go of it.
      const transaction = database.transaction(STORE, mode, {
        durability: 'strict',
      })
      let result: T
      let reason: Error | null = null
      transaction.oncomplete = () => resolve(result)
      transaction.onabort = () =>
        reject(reason ?? transaction.error ?? new Error('it was interrupted'))
      work(
        transaction.objectStore(STORE),
        (value) => {
          result = value
        },
        (why) => {
          reason = why
          transaction.abort()
        },
      )
    })
  } finally {
    database.close()
  }
}

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    if (typeof indexedDB === 'undefined')
      return reject(new Error('this browser keeps nothing here'))
    const request = indexedDB.open(NAME, 1)
    request.onupgradeneeded = () =>
      request.result.createObjectStore(STORE, { keyPath: 'id' })
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })
}
