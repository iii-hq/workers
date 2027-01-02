/**
 * What the person sent, until the harness has it, and how they are changing a queued
 * message, until that is saved. The composer is empty by then, and the
 * files may upload for a long time: a page that goes away meanwhile would take the words
 * and the files with it.
 *
 * Kept in IndexedDB, files and all. Each tab holds a lock as long as it lives, and only
 * what a tab that is gone left behind is taken over, so no two tabs bring the same message
 * back. Without either, nothing is kept, and the chat works as it did.
 */

import type { Attachment } from '@/types/chat'
import { putWithFiles, readWithFiles } from './outbox-files'

export type LostFile = Pick<Attachment, 'name' | 'size'>

export interface KeptMessage {
  /** The entry id the message gets in the chat. */
  id: string
  conversationId: string
  text: string
  attachments: Attachment[]
  /** `preparing`: its files upload, and the harness was not asked yet. `out`: it was, and may have it. */
  state: 'preparing' | 'out'
  /** Its chat has no session yet, so nothing else knows of that chat after a reload. */
  newChat?: boolean
  /** The queued message whose edit this is: it was not sent. */
  editOf?: string
  /** Where it was open: the message is held in the queue for that. */
  editor?: string
  /** That edit was in the composer already, and why: its message stays as it is. */
  drafted?: 'edit' | 'unsure'
  /** Its words are in the saved draft, whatever became of them there: only files can be
   *  missing. */
  wordsSaved?: boolean
  /** Files that the page took with it: only the words were written in time. */
  lostFiles?: LostFile[]
  tab: string
  at: number
}

/** Where they are kept. `claim` changes the tab of those that still are `from`'s. */
export interface OutboxStore {
  all(): Promise<KeptMessage[]>
  put(message: KeptMessage): Promise<void>
  patch(id: string, change: Partial<KeptMessage>): Promise<void>
  remove(id: string): Promise<void>
  claim(id: string, from: string, to: string): Promise<boolean>
}

const DATABASE = 'iii-console-outbox'
const STORE = 'messages'
const LOCK = 'iii-console-tab:'
const WRITTEN_WITHIN_MS = 1000
/** Nobody opened the chat for so long: it is not brought back out of the blue. */
const MAX_AGE_MS = 30 * 24 * 60 * 60 * 1000

function openDatabase(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1)
    request.onupgradeneeded = () => {
      request.result.createObjectStore(STORE, { keyPath: 'id' })
    }
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
    request.onblocked = () => reject(new Error('the outbox is blocked'))
  })
}

/** Runs `work` in one transaction; its result once that is written. */
async function within<T>(
  mode: IDBTransactionMode,
  work: (store: IDBObjectStore, done: (result: T) => void) => void,
): Promise<T | undefined> {
  const database = await openDatabase()
  try {
    return await new Promise<T | undefined>((resolve, reject) => {
      const transaction = database.transaction(STORE, mode)
      let result: T | undefined
      transaction.oncomplete = () => resolve(result)
      transaction.onabort = () => reject(transaction.error)
      work(transaction.objectStore(STORE), (value) => {
        result = value
      })
    })
  } finally {
    database.close()
  }
}

/** Changes the message `id` when it is still there and `may` says so. */
function change(
  id: string,
  next: Partial<KeptMessage>,
  may: (message: KeptMessage) => boolean = () => true,
): Promise<boolean | undefined> {
  return within<boolean>('readwrite', (store, done) => {
    const request = store.get(id)
    request.onsuccess = () => {
      const message = request.result as KeptMessage | undefined
      if (!message || !may(message)) return
      store.put({ ...message, ...next })
      done(true)
    }
  })
}

const browserStore: OutboxStore = {
  all: async () => {
    const all = await within<KeptMessage[]>('readonly', (store, done) => {
      const request = store.getAll()
      request.onsuccess = () => done(request.result as KeptMessage[])
    })
    return (all ?? []).map(readWithFiles)
  },
  put: (message) =>
    putWithFiles(message, async (value) => {
      await within('readwrite', (store) => store.put(value))
    }),
  patch: async (id, next) => {
    await change(id, next)
  },
  remove: async (id) => {
    await within('readwrite', (store) => store.delete(id))
  },
  claim: async (id, from, to) =>
    (await change(id, { tab: to }, (message) => message.tab === from)) === true,
}

let testStore: OutboxStore | null = null
export function setOutboxStoreForTests(store: OutboxStore | null): void {
  testStore = store
}

function store(): OutboxStore | null {
  if (testStore) return testStore
  const works =
    typeof indexedDB !== 'undefined' &&
    typeof navigator !== 'undefined' &&
    !!navigator.locks
  return works ? browserStore : null
}

const tab =
  globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`
/** This tab, by a name that outlives a reload: what it had open in the queue is still its own. */
export function lastingTab(): string {
  const key = 'iii-console-editor'
  try {
    const known = sessionStorage.getItem(key)
    if (known) return known
    sessionStorage.setItem(key, tab)
  } catch {
    // Not allowed: a message left open stays paused then.
  }
  return tab
}
let alive: Promise<void> | null = null

/** Resolves once this tab holds its lock, which it does until it is gone. */
function saysItLives(): Promise<void> {
  if (testStore) return Promise.resolve()
  alive ??= new Promise((resolve, reject) => {
    // Refused, nothing is kept: another tab would take it for left behind.
    navigator.locks
      .request(`${LOCK}${tab}`, () => {
        resolve()
        return new Promise<never>(() => {})
      })
      .catch(reject)
  })
  return alive
}

async function livingTabs(): Promise<ReadonlySet<string>> {
  const { held } = await navigator.locks.query()
  const names = (held ?? []).map((lock) => lock.name ?? '')
  return new Set(
    names.flatMap((name) =>
      name.startsWith(LOCK) ? [name.slice(LOCK.length)] : [],
    ),
  )
}

/** The words alone, written at once: a page that goes away in the moment of the send does not
 *  wait for the database. They go when that has the message. */
const FIRST = 'iii-console-outbox:'
const firstWords = {
  write(message: KeptMessage): void {
    const { attachments, ...rest } = message
    // By the name on the person's disk: a second `image.png` is `image-2.png` here.
    const lostFiles = attachments.map(({ file, name, size }) => ({
      name: file?.name || name,
      size,
    }))
    try {
      const words = JSON.stringify({ ...rest, lostFiles })
      localStorage.setItem(`${FIRST}${message.id}`, words)
    } catch {
      // Full, or not allowed: the database has to be quick enough.
    }
  },
  /** While they are still there. */
  patch(id: string, change: Partial<KeptMessage>): void {
    try {
      const words = localStorage.getItem(`${FIRST}${id}`)
      if (words === null) return
      const next = { ...JSON.parse(words), ...change }
      localStorage.setItem(`${FIRST}${id}`, JSON.stringify(next))
    } catch {
      // As above.
    }
  },
  forget(id: string): void {
    try {
      localStorage.removeItem(`${FIRST}${id}`)
    } catch {
      // As above.
    }
  },
  /** Unless newer ones were written since. */
  forgetUntil(id: string, at: number): void {
    const words = this.all().find((message) => message.id === id)
    if (words && words.at <= at) this.forget(id)
  },
  all(): KeptMessage[] {
    try {
      return Object.keys(localStorage)
        .filter((key) => key.startsWith(FIRST))
        .map((key) => JSON.parse(localStorage.getItem(key) ?? 'null'))
        .filter((message) => typeof message?.text === 'string')
        .map((message) => ({ ...message, attachments: [] }))
    } catch {
      return []
    }
  },
}

/** Puts words that never got into the database there, as their page would have. */
async function catchUp(at: OutboxStore): Promise<void> {
  for (const { id, at: sent } of firstWords.all()) {
    if (Date.now() - sent > MAX_AGE_MS) firstWords.forget(id)
  }
  if (firstWords.all().length === 0) return
  const move = async () => {
    const there = new Map((await at.all()).map((kept) => [kept.id, kept.at]))
    const living = testStore ? new Set<string>() : await livingTabs()
    for (const message of firstWords.all()) {
      if (message.tab === tab || living.has(message.tab)) continue
      const { id, state, newChat, wordsSaved, editOf, text } = message
      const keptAt = there.get(id)
      if (keptAt === undefined) await at.put(message)
      // The database can lag behind what was written at once.
      else {
        await at.patch(id, {
          state,
          ...(newChat === undefined ? {} : { newChat }),
          ...(wordsSaved ? { wordsSaved } : {}),
          ...(editOf !== undefined && message.at > keptAt ? { text } : {}),
        })
      }
      firstWords.forget(message.id)
    }
  }
  // One tab at a time, or a slower one would put it back after another took it over.
  await (testStore ? move() : navigator.locks.request(`${FIRST}move`, move))
}

export interface Kept {
  /** Nothing said yet that it is `done`. */
  readonly open: boolean
  /** The session of a new chat is there. */
  hasSession(): void
  /** The harness is asked next. What it answers is to be waited for: a page that goes
   *  away right after the call must find that written. `null` when it stands there
   *  already, and the send goes out at once. */
  out(): Promise<void> | null
  /** Its words are in the saved draft, and a file is not yet. */
  inDraft(): void
  /** The harness has it, or the words are safe elsewhere. */
  done(): void
}

const nothingKept: Kept = {
  open: false,
  hasSession() {},
  out: () => null,
  inDraft() {},
  done() {},
}

/**
 * Keeps the message from now on. Each step is written after the one before it. Without
 * files nothing holds the send up, so it counts as `out` from the start.
 */
export function keepMessage(
  message: Pick<
    KeptMessage,
    'id' | 'conversationId' | 'text' | 'attachments' | 'newChat'
  >,
): Kept {
  const at = store()
  if (!at) return nothingKept
  const { id } = message
  const state = message.attachments.length > 0 ? 'preparing' : 'out'
  const copy: KeptMessage = { ...message, state, tab, at: Date.now() }
  firstWords.write(copy)
  let session = message.newChat
  let written = false
  let steps = saysItLives()
    .then(() => at.put(copy))
    .then(() => {
      written = true
    })
  // Not before the last step so far: the words say how far it had come until then.
  const forgetWords = () => {
    const last = steps
    const forget = () => {
      if (written && last === steps) firstWords.forget(id)
    }
    last.then(forget, () => {})
  }
  forgetWords()
  let over = false
  const then = (step: () => Promise<void>) => {
    if (over) return
    // A step that failed keeps none of the later ones from trying.
    steps = steps.catch(() => {}).then(step)
    steps.catch((error) => {
      if (import.meta.env.DEV) console.warn('[outbox]', error)
    })
    forgetWords()
  }
  steps.catch(() => {})
  return {
    get open() {
      return !over
    },
    hasSession: () => {
      session = false
      firstWords.patch(id, { newChat: false })
      then(() => at.patch(id, { newChat: false }))
    },
    out: () => {
      if (state === 'out') return null
      // Anew: they went when the database had the message, and it can hang now.
      if (!over) firstWords.write({ ...copy, newChat: session, state: 'out' })
      then(() => at.patch(id, { state: 'out' }))
      // A browser whose storage hangs does not keep the message from going out.
      const enough = new Promise<void>((resolve) =>
        setTimeout(resolve, WRITTEN_WITHIN_MS),
      )
      return Promise.race([steps.catch(() => {}), enough])
    },
    inDraft: () => {
      firstWords.patch(id, { wordsSaved: true })
      then(() => at.patch(id, { wordsSaved: true }))
    },
    done: () => {
      firstWords.forget(id)
      then(() => at.remove(id))
      over = true
    },
  }
}

/** Another tab can have the same message open. */
const idOfEdit = (queuedId: string) => `edit of ${queuedId} in ${tab}`

/** What was asked for last of each edit's copy, so nothing is written after it went. */
const editSteps = new Map<string, Promise<void>>()
function nextOfEdit(id: string, step: () => Promise<void>): void {
  const next = (editSteps.get(id) ?? Promise.resolve())
    .then(step)
    .catch(() => {})
    .finally(() => {
      if (editSteps.get(id) === next) editSteps.delete(id)
    })
  editSteps.set(id, next)
}

type Edit = Pick<KeptMessage, 'text' | 'attachments' | 'editor'>

let lastStamp = 0
/** Never the same twice: what was typed last counts. */
function nextStamp(): number {
  lastStamp = Math.max(Date.now(), lastStamp + 1)
  return lastStamp
}

function putEdit(
  id: string,
  conversationId: string,
  editOf: string,
  { text, attachments, editor }: Edit,
  drafted?: KeptMessage['drafted'],
): void {
  const at = store()
  if (!at) return
  const keptAt = nextStamp()
  nextOfEdit(id, async () => {
    await saysItLives()
    await at.put({
      id,
      conversationId,
      text,
      attachments,
      editOf,
      ...(editor ? { editor } : {}),
      ...(drafted ? { drafted } : {}),
      state: 'preparing',
      tab,
      at: keptAt,
    })
    firstWords.forgetUntil(id, keptAt)
  })
}

/** The words of an edit as they are typed, written at once. {@link keepEdit} follows when
 *  the person pauses, files and all. */
export function noteEdit(
  conversationId: string,
  queuedId: string,
  edit: Edit,
): void {
  if (!store()) return
  firstWords.write({
    ...edit,
    id: idOfEdit(queuedId),
    conversationId,
    editOf: queuedId,
    state: 'preparing',
    tab,
    at: nextStamp(),
  })
}

/** Keeps how a queued message is changed right now, in place of what was kept before. */
export function keepEdit(
  conversationId: string,
  queuedId: string,
  edit: Edit,
): void {
  putEdit(idOfEdit(queuedId), conversationId, queuedId, edit)
}

let draftedEdits = 0
/** Keeps an edit that ended in the composer, apart from the next one of the same message,
 *  until what it answers is called. */
export function keepDraftedEdit(
  conversationId: string,
  queuedId: string,
  edit: Edit,
  why: 'edit' | 'unsure',
): Pick<Kept, 'inDraft' | 'done'> {
  draftedEdits += 1
  const id = `${idOfEdit(queuedId)}, draft ${draftedEdits}`
  putEdit(id, conversationId, queuedId, edit, why)
  return {
    inDraft: () => patchEdit(id, { wordsSaved: true }),
    done: () => dropEdit(id),
  }
}

/** This tab's edit is saved, given up, or back in the composer. */
export function forgetEdit(queuedId: string): void {
  dropEdit(idOfEdit(queuedId))
}
function patchEdit(id: string, next: Partial<KeptMessage>): void {
  const at = store()
  if (at) nextOfEdit(id, () => at.patch(id, next))
}
function dropEdit(id: string): void {
  firstWords.forget(id)
  const at = store()
  if (at) nextOfEdit(id, () => at.remove(id))
}

/** The chat is deleted: what it still kept goes with it. */
export async function forgetChat(conversationId: string): Promise<void> {
  for (const message of firstWords.all()) {
    if (message.conversationId === conversationId) firstWords.forget(message.id)
  }
  const at = store()
  const all = (await at?.all().catch(() => [])) ?? []
  const own = all.filter((message) => message.conversationId === conversationId)
  await Promise.all(own.map((message) => at?.remove(message.id)))
}

export type Left = KeptMessage & {
  done: () => Promise<void>
  inDraft: () => Promise<void>
  /** An edit that goes to the composer: another reload leaves its message alone. */
  toDraft: (why: 'edit' | 'unsure') => Promise<void>
}

/**
 * The messages that a page that is gone left behind in this chat, in the order they were
 * sent. Those of a chat that never got a session go to any new one, unless `isThere` says
 * that theirs is still open. They are this tab's from now on: call `done` for each once it
 * is settled.
 */
export function takeOverMessages(
  conversationId: string,
  newChat = false,
  isThere: (conversationId: string) => boolean = () => false,
): Promise<Left[]> {
  return takeOver(
    (message) =>
      message.editOf === undefined &&
      // Its own in any case: that its session came may not be written down.
      (message.conversationId === conversationId ||
        (newChat &&
          message.newChat === true &&
          !isThere(message.conversationId))),
  )
}

/** Whether edits of this chat's queued messages are kept, by whichever tab. */
export async function hasKeptEdits(conversationId: string): Promise<boolean> {
  const all = (await store()?.all()) ?? []
  return [...all, ...firstWords.all()].some(
    (message) =>
      message.editOf !== undefined &&
      message.conversationId === conversationId &&
      message.tab !== tab,
  )
}

/** {@link takeOverMessages} for the edits of this chat's queued messages. */
export function takeOverEdits(conversationId: string): Promise<Left[]> {
  return takeOver(
    (message) =>
      message.editOf !== undefined && message.conversationId === conversationId,
  )
}

async function takeOver(
  mine: (message: KeptMessage) => boolean,
): Promise<Left[]> {
  const at = store()
  if (!at) return []
  // From when the chat opens, not only from its first send: another tab could take that
  // for left behind.
  await saysItLives()
  await catchUp(at)
  const left = (await at.all()).filter((message) => message.tab !== tab)
  const old = left.filter((message) => Date.now() - message.at > MAX_AGE_MS)
  await Promise.all(old.map((message) => at.remove(message.id)))
  const found = left.filter(
    (message) => mine(message) && !old.includes(message),
  )
  if (found.length === 0) return []
  const living = testStore ? new Set<string>() : await livingTabs()
  const taken: KeptMessage[] = []
  for (const message of found.sort((a, b) => a.at - b.at)) {
    if (living.has(message.tab)) continue
    if (await at.claim(message.id, message.tab, tab)) taken.push(message)
  }
  return taken.map((message) => ({
    ...message,
    done: () => at.remove(message.id),
    inDraft: () => at.patch(message.id, { wordsSaved: true }),
    toDraft: (drafted) => at.patch(message.id, { drafted }),
  }))
}
