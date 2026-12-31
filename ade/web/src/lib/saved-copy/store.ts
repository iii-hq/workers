/**
 * What this browser keeps of an engine's chats, so that opening the ADE shows
 * the last screen before the engine has answered.
 *
 * It is a copy to look at, never a source: callers show it as saved, act on
 * nothing in it, and drop it once the engine has answered.
 *
 * - The database holds one engine's data. Opened for another engine, it is
 *   emptied first, so a different engine behind the same address never shows
 *   the old one's chats.
 * - A chat that was deleted leaves its id behind, so another tab that still
 *   holds the chat can't write it back.
 * - Nothing here rejects. Where the browser stores nothing (a private window,
 *   a full disk, blocked storage) there is no copy, and the ADE opens as it
 *   does without one.
 */

const DATABASE = 'iii-ade-saved-copy'
const VERSION = 1
/** One small record per saved value: what the limits are checked against. */
const INDEX = 'index'
const VALUES = 'values'
const ENGINE_KEY = 'engine'

export const SAVED_COPY_LIMITS = {
  /** The list, and each chat, in bytes of UTF-8 JSON. */
  length: 256 * 1024,
  /** The chats that were on screen last. */
  chats: 10,
  ageMs: 30 * 24 * 60 * 60_000,
  /** What was said is kept for less long than the list. */
  chatAgeMs: 7 * 24 * 60 * 60_000,
  /** Ids of deleted chats that are remembered. */
  deleted: 500,
}

interface IndexRecord {
  key: string
  /** The server's time for this chat. Older copies have only the local time. */
  revision?: number
  savedAt: number
}

export interface Saved<T> {
  value: T
  savedAt: number
}

export interface SavedCopy {
  readList<T extends SavedRow>(): Promise<Saved<T[]> | null>
  /** `value` as of `savedAt`; an older one never replaces a newer one. `false`
   *  when the browser could not store it. */
  writeList(
    rows: readonly SavedRow[],
    savedAt: number,
    excluded?: ReadonlySet<string>,
  ): Promise<boolean>
  /** Current chats and their revisions, without reading their text. */
  chatRevisions(): Promise<ReadonlyMap<string, number | undefined>>
  readChat<T>(sessionId: string): Promise<Saved<T[]> | null>
  /** The end of a chat, oldest message first; the oldest go when it is long.
   * An open chat can be confirmed outside the saved list's first 200 rows. */
  writeChat(
    sessionId: string,
    messages: readonly unknown[],
    savedAt: number,
    options?: { revision: number; refresh?: boolean; confirmed?: boolean },
  ): Promise<boolean>
  /** Chats the engine no longer has: gone now, and not to be written again.
   *  Another engine's copy is left alone, unless this one's id is not known
   *  yet (`''`). */
  deleteChats(
    sessionIds: readonly string[],
    at: number,
    reason?: 'deleted' | 'archived',
  ): Promise<void>
}

export interface SavedRow {
  session_id: string
}

const LIST_KEY = 'list'
const DELETED = 'deleted:'
const deletedKey = (sessionId: string) => `${DELETED}${sessionId}`
const CHAT = 'chat:'
const chatKey = (sessionId: string) => `${CHAT}${sessionId}`

function openDatabase(
  factory: IDBFactory,
  onClosed: () => void,
): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = factory.open(DATABASE, VERSION)
    request.onupgradeneeded = () => {
      const names = request.result.objectStoreNames
      if (!names.contains(INDEX))
        request.result.createObjectStore(INDEX, { keyPath: 'key' })
      if (!names.contains(VALUES)) request.result.createObjectStore(VALUES)
    }
    request.onsuccess = () => {
      // A tab with a newer version, or one that forgets the copy, must not
      // wait for this one.
      request.result.onversionchange = () => {
        request.result.close()
        onClosed()
      }
      resolve(request.result)
    }
    request.onerror = () => reject(request.error)
    request.onblocked = () => reject(new Error('saved copy is blocked'))
  })
}

const answer = <T>(request: IDBRequest<T>): Promise<T> =>
  new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
  })

interface Stores {
  index: IDBObjectStore
  values: IDBObjectStore
}

function browserFactory(): IDBFactory | undefined {
  try {
    return globalThis.indexedDB ?? undefined
  } catch {
    // Reading the property itself throws where storage is blocked.
    return undefined
  }
}

export function openSavedCopy(
  engine: string,
  factory: IDBFactory | undefined = browserFactory(),
): SavedCopy {
  let database: Promise<IDBDatabase> | null = null

  /** One transaction over both stores; `fallback` when it can't be done. */
  async function run<T>(
    mode: IDBTransactionMode,
    fallback: T,
    work: (stores: Stores) => Promise<T>,
  ): Promise<T> {
    if (!factory) return fallback
    try {
      database ??= openDatabase(factory, () => {
        database = null
      })
      const transaction = (await database).transaction([INDEX, VALUES], mode)
      const done = new Promise<void>((resolve, reject) => {
        transaction.oncomplete = () => resolve()
        transaction.onabort = () => reject(transaction.error)
      })
      // `work` may fail first; its error is the one that is handled below.
      done.catch(() => {})
      const result = await work({
        index: transaction.objectStore(INDEX),
        values: transaction.objectStore(VALUES),
      })
      await done
      return result
    } catch {
      database?.then((broken) => broken.close()).catch(() => {})
      database = null
      return fallback
    }
  }

  /** Whose copy it is. Another engine's is emptied before the first write. */
  async function own({ values }: Stores): Promise<boolean> {
    return (await answer(values.get(ENGINE_KEY))) === engine
  }
  async function claim(stores: Stores): Promise<void> {
    if (await own(stores)) return
    stores.index.clear()
    stores.values.clear()
    stores.values.put(engine, ENGINE_KEY)
  }

  return {
    readList: <T extends SavedRow>() =>
      run<Saved<T[]> | null>('readonly', null, async (stores) => {
        if (!(await own(stores))) return null
        const [record, value] = await Promise.all([
          answer<IndexRecord | undefined>(stores.index.get(LIST_KEY)),
          answer<T[] | undefined>(stores.values.get(LIST_KEY)),
        ])
        if (!record || !value || !current(record)) return null
        return { value, savedAt: record.savedAt }
      }),
    writeList: (rows, savedAt, excluded) =>
      run('readwrite', false, async (stores) => {
        await claim(stores)
        const records: IndexRecord[] = await answer(stores.index.getAll())
        const before = records.find((record) => record.key === LIST_KEY)
        if (before && current(before) && before.savedAt > savedAt) return true
        const gone = remembered(records)
        for (const { key } of records) {
          if (key.startsWith(DELETED) && !gone.has(key))
            stores.index.delete(key)
        }
        const kept = rows.filter((row) => !gone.has(deletedKey(row.session_id)))
        // The saved rows may cover only the first page of the directory.
        await keepChats(stores, records, excluded)
        // Too long to keep: better none than one that is out of date.
        if (jsonBytes(kept) > SAVED_COPY_LIMITS.length) {
          stores.values.delete(LIST_KEY)
          stores.index.delete(LIST_KEY)
          return true
        }
        stores.values.put(kept, LIST_KEY)
        stores.index.put({ key: LIST_KEY, savedAt } satisfies IndexRecord)
        return true
      }),
    chatRevisions: () =>
      run('readonly', new Map<string, number | undefined>(), async (stores) => {
        const revisions = new Map<string, number | undefined>()
        if (!(await own(stores))) return revisions
        const records: IndexRecord[] = await answer(stores.index.getAll())
        for (const record of records) {
          if (record.key.startsWith(CHAT) && current(record))
            revisions.set(record.key.slice(CHAT.length), record.revision)
        }
        return revisions
      }),
    readChat: <T>(sessionId: string) =>
      run<Saved<T[]> | null>('readonly', null, async (stores) => {
        if (!(await own(stores))) return null
        const key = chatKey(sessionId)
        const [record, value] = await Promise.all([
          answer<IndexRecord | undefined>(stores.index.get(key)),
          answer<T[] | undefined>(stores.values.get(key)),
        ])
        if (!record || !value || !current(record)) return null
        return { value, savedAt: record.savedAt }
      }),
    writeChat: (sessionId, messages, savedAt, options) =>
      run('readwrite', false, async (stores) => {
        if (!(await own(stores))) return false
        if (!options?.confirmed) {
          const rows = await answer<SavedRow[] | undefined>(
            stores.values.get(LIST_KEY),
          )
          if (!rows?.some((row) => row.session_id === sessionId)) return false
        }
        const records: IndexRecord[] = await answer(stores.index.getAll())
        if (
          records.some(
            (record) => record.key === deletedKey(sessionId) && current(record),
          )
        )
          return false
        const key = chatKey(sessionId)
        const before = records.find(
          (record) => record.key === key && current(record),
        )
        if (options?.refresh && !before) return false
        if (before) {
          // Both tabs know the server's order. Local time settles ties.
          const newer =
            before.revision !== undefined &&
            options &&
            before.revision !== options.revision
              ? before.revision > options.revision
              : before.savedAt > savedAt
          if (newer) return true
        }
        const kept = lastThatFit(messages)
        const others = records.filter((record) => record.key !== key)
        if (kept.length) {
          const record: IndexRecord = {
            key,
            savedAt,
            revision: options?.revision,
          }
          stores.values.put(kept, key)
          stores.index.put(record)
          others.push(record)
        }
        await keepChats(stores, others)
        return true
      }),
    deleteChats: (sessionIds, at, reason) =>
      run('readwrite', undefined, async (stores) => {
        const owner = await answer(stores.values.get(ENGINE_KEY))
        if (owner && engine && owner !== engine) return
        if (!owner) {
          // Nothing is saved yet, and nobody knows whose it would be.
          if (!engine) return
          // Another tab may be about to save a list that still has the chat.
          await claim(stores)
        }
        const gone = new Set(sessionIds)
        const rows = await answer<SavedRow[] | undefined>(
          stores.values.get(LIST_KEY),
        )
        if (rows?.some((row) => gone.has(row.session_id)))
          stores.values.put(
            rows.filter((row) => !gone.has(row.session_id)),
            LIST_KEY,
          )
        for (const sessionId of gone) {
          stores.values.delete(chatKey(sessionId))
          stores.index.delete(chatKey(sessionId))
          // An unarchive can bring this chat back with the same id.
          if (reason === 'archived') continue
          stores.index.put({
            key: deletedKey(sessionId),
            savedAt: at,
          } satisfies IndexRecord)
        }
      }),
  }
}

/** Not too old, and not from the future: that clock was wrong. */
function current({ key, savedAt }: IndexRecord): boolean {
  const age = Date.now() - savedAt
  const { ageMs, chatAgeMs } = SAVED_COPY_LIMITS
  return age >= 0 && age <= (key.startsWith(CHAT) ? chatAgeMs : ageMs)
}

/** The marks of deleted chats that stay: the newest, up to the limit. */
function remembered(records: readonly IndexRecord[]): ReadonlySet<string> {
  return new Set(
    records
      .filter((record) => record.key.startsWith(DELETED) && current(record))
      .sort((a, b) => b.savedAt - a.savedAt)
      .slice(0, SAVED_COPY_LIMITS.deleted)
      .map((record) => record.key),
  )
}

const encoder = new TextEncoder()
const jsonBytes = (value: unknown) =>
  encoder.encode(JSON.stringify(value)).byteLength

/** As many of the last messages as may be kept of one chat. */
function lastThatFit(messages: readonly unknown[]): unknown[] {
  let length = 2
  let from = messages.length
  while (from > 0) {
    if (from < messages.length) length++ // comma
    length += jsonBytes(messages[from - 1])
    if (length > SAVED_COPY_LIMITS.length) break
    from--
  }
  return messages.slice(from)
}

/**
 * Keep the most recently saved chats except those known to be gone.
 */
async function keepChats(
  stores: Stores,
  records: readonly IndexRecord[],
  excluded?: ReadonlySet<string>,
): Promise<void> {
  const chats = records.filter((record) => record.key.startsWith(CHAT))
  const kept = new Set(
    chats
      .filter(
        (record) =>
          current(record) && !excluded?.has(record.key.slice(CHAT.length)),
      )
      .sort((a, b) => b.savedAt - a.savedAt)
      .slice(0, SAVED_COPY_LIMITS.chats)
      .map((record) => record.key),
  )
  const keys = await answer(stores.values.getAllKeys())
  for (const key of new Set([...keys, ...chats.map((chat) => chat.key)])) {
    if (typeof key !== 'string' || !key.startsWith(CHAT) || kept.has(key))
      continue
    stores.values.delete(key)
    stores.index.delete(key)
  }
}

/** Delete everything that was saved: the switch is off, or nobody is signed in. */
export function forgetSavedCopy(
  factory: IDBFactory | undefined = browserFactory(),
): Promise<void> {
  return new Promise((resolve) => {
    try {
      if (!factory) return resolve()
      const request = factory.deleteDatabase(DATABASE)
      request.onsuccess = () => resolve()
      request.onerror = () => resolve()
      // Another tab still has it open; it closes on `versionchange`, and the
      // browser deletes it then.
      request.onblocked = () => resolve()
    } catch {
      resolve()
    }
  })
}
