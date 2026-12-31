/**
 * The files attached to chats that were never sent. Their bytes are too big
 * for the record in `unsent-chats.ts`, so they lie in IndexedDB, one entry per
 * file. A chat's record names a file only once its bytes are in here
 * (`isKept`): a chip that comes back can always be sent.
 */
import type { Attachment } from '@/types/chat'

const DATABASE = 'iii-unsent-files'
const STORE = 'files'
/** Entries no chat names are cleared after this: another tab may be about to. */
const ORPHAN_MS = 24 * 60 * 60 * 1000

interface KeptFile {
  chat: string
  id: string
  file: File
  dataUrl?: string
  savedAt: number
}

/** The files known to be stored, by attachment id. */
const kept = new Set<string>()

export function isKept(attachment: Attachment): boolean {
  return kept.has(attachment.id)
}

/** Files a stored record names are in the store: that is when it names them. */
export function markKept(attachments: readonly Attachment[]): void {
  for (const attachment of attachments) kept.add(attachment.id)
}

function open(): Promise<IDBDatabase> {
  if (typeof indexedDB === 'undefined')
    return Promise.reject(new Error('IndexedDB is unavailable'))
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1)
    request.onupgradeneeded = () =>
      request.result.createObjectStore(STORE, { keyPath: ['chat', 'id'] })
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
    request.onblocked = () => reject(new Error('The file store is blocked'))
  })
}

/** Run one transaction and wait until it is really written. */
async function transact<T>(
  mode: IDBTransactionMode,
  run: (store: IDBObjectStore) => IDBRequest<T> | undefined,
): Promise<T | undefined> {
  const database = await open()
  try {
    return await new Promise((resolve, reject) => {
      const transaction = database.transaction(STORE, mode)
      const request = run(transaction.objectStore(STORE))
      transaction.oncomplete = () => resolve(request?.result)
      transaction.onerror = () => reject(transaction.error)
      transaction.onabort = () => reject(transaction.error)
    })
  } finally {
    database.close()
  }
}

/** Every entry of one chat: `[]` sorts after any string. */
const ofChat = (chat: string) => IDBKeyRange.bound([chat], [chat, []])

/** One change after the other: each looks at what the one before left. */
let changes: Promise<unknown> = Promise.resolve()

/**
 * Make the store hold exactly these files for a chat. Resolves `true` when
 * they are all in it; `false` when one is missing (no room, or no store).
 */
export function keepUnsentFiles(
  chat: string,
  attachments: readonly Attachment[],
): Promise<boolean> {
  const change = changes.then(() => writeFiles(chat, attachments))
  changes = change
  return change
}

async function writeFiles(
  chat: string,
  attachments: readonly Attachment[],
): Promise<boolean> {
  const stored = new Set<string>()
  try {
    await transact('readwrite', (store) => {
      const keys = store.getAllKeys(ofChat(chat))
      keys.onsuccess = () => {
        for (const key of keys.result) stored.add((key as [string, string])[1])
        for (const { id, file, dataUrl } of attachments) {
          if (stored.has(id) || !file) continue
          const entry: KeptFile = { chat, id, file, savedAt: Date.now() }
          store.put(dataUrl ? { ...entry, dataUrl } : entry)
          stored.add(id)
        }
        const wanted = new Set(attachments.map((a) => a.id))
        for (const id of stored) {
          if (wanted.has(id)) continue
          store.delete([chat, id])
          // Unnamed before its bytes go, so no record can name it any more.
          kept.delete(id)
        }
      }
      return undefined
    })
  } catch {
    return false
  }
  const missing = attachments.filter((a) => !stored.has(a.id))
  for (const { id } of missing) kept.delete(id)
  markKept(attachments.filter((a) => stored.has(a.id)))
  return missing.length === 0
}

/** The bytes of a chat's files, by attachment id; `null` when unreadable. */
export async function loadUnsentFiles(
  chat: string,
): Promise<Map<string, Pick<Attachment, 'file' | 'dataUrl'>> | null> {
  try {
    const files = await transact<KeptFile[]>('readonly', (store) =>
      store.getAll(ofChat(chat)),
    )
    return new Map(
      (files ?? []).map(({ id, file, dataUrl }) => [
        id,
        dataUrl ? { file, dataUrl } : { file },
      ]),
    )
  } catch {
    return null
  }
}

/** A chip that has only its name: neither its bytes nor a stored copy. */
export const isNameOnly = (attachment: Attachment): boolean =>
  !attachment.file && !attachment.attachmentId

/**
 * The attachments with their bytes, for a send that comes before they were
 * read back. The names of those that have none are in `lost`; `unread` when
 * that is only because the store could not be read.
 */
export async function withBytes(
  chat: string,
  attachments: Attachment[],
): Promise<{ attachments: Attachment[]; lost: string[]; unread: boolean }> {
  if (!attachments.some(isNameOnly))
    return { attachments, lost: [], unread: false }
  const found = await loadUnsentFiles(chat)
  const filled = attachments.map((a) =>
    isNameOnly(a) ? { ...a, ...found?.get(a.id) } : a,
  )
  return {
    attachments: filled,
    lost: filled.filter(isNameOnly).map((a) => a.name),
    unread: found === null,
  }
}

/** The chat was sent, or its discard stands. */
export async function forgetUnsentFiles(chat: string): Promise<void> {
  await keepUnsentFiles(chat, [])
}

/** Clear what a closed tab left behind: old files of chats nobody keeps. */
export async function sweepUnsentFiles(
  chats: ReadonlySet<string>,
  now = Date.now(),
): Promise<void> {
  try {
    await transact('readwrite', (store) => {
      const cursor = store.openCursor()
      cursor.onsuccess = () => {
        const at = cursor.result
        if (!at) return
        const { chat, savedAt } = at.value as KeptFile
        if (!chats.has(chat) && now - savedAt > ORPHAN_MS) at.delete()
        at.continue()
      }
      return undefined
    })
  } catch {
    /* No store: nothing to clear. */
  }
}
