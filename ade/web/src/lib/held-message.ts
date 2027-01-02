/**
 * The first message of a new chat until the harness has it, so that a
 * reload in between brings it back, files and choices included. One entry for
 * each chat, for this tab only (`sessionStorage`); that other tabs don't offer
 * the same message meanwhile is `going-chats`' part. Files go to IndexedDB
 * under the chat's id.
 *
 * Everything here is best effort: without storage only a reload in the middle
 * of a start loses the message.
 */
import {
  type DraftPlaces,
  placedChips,
  placesOf,
} from '@/lib/attachments/draft-attachments'
import { shiftOffsets } from '@/lib/attachments/placement'
import { isChatStarting } from '@/lib/chat-start'
import type { Attachment, Conversation, UserMessage } from '@/types/chat'

const KEY = 'iii-starting-chat:'
/** What the person chose for the chat before it had a session to keep it. */
const CHOICES = [
  'title',
  'titleManual',
  'model',
  'thinkingLevel',
  'speed',
  'harness',
  'agentProfile',
  'systemPrompt',
  'skills',
  'memoryBank',
  'workingDir',
  'keepFolder',
  'pickedWorktree',
  'noProject',
  'projectId',
  'sessionMetadata',
] as const satisfies readonly (keyof Conversation)[]
const STORE = 'files'

export interface HeldMessage {
  chatId: string
  text: string
  choices: Partial<Pick<Conversation, (typeof CHOICES)[number]>>
  /** It is the chat's draft again; `text`, `choices` and files follow it. */
  returned?: true
  /** The message was on its way, as this transcript entry. */
  sent?: string
}

/* Which chats have a message held, whether or not the browser stores it. */

let held: Map<string, string> | null = null
/** Those that are a draft again, not on their way. */
const returned = new Set<string>()
/** What this page knows about: opening the chat takes nothing back. */
const ours = new Set<string>()

/** What this page sends right now, as the row it will be in its chat. */
const going = new Map<string, UserMessage>()

const listeners = new Set<() => void>()

/** Their words, by chat id. */
function heldChats(): Map<string, string> {
  if (held) return held
  held = new Map()
  for (const { chatId, text } of [...heldMessages(), ...heldMessages(true)])
    held.set(chatId, text)
  return held
}

export function isMessageHeld(chatId: string): boolean {
  return heldChats().has(chatId)
}

export function heldText(chatId: string): string | undefined {
  return heldChats().get(chatId)
}

/** The message that is on its way out of this page; not one that a reload
    brought back, which stands in the composer. */
export function goingMessage(chatId: string): UserMessage | undefined {
  return going.get(chatId)
}

export function onHeldMessages(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

// A stable view for useSyncExternalStore. The working map changes in place.
let snapshot: ReadonlyMap<string, string> | undefined
export function heldTextByChat(): ReadonlyMap<string, string> {
  snapshot ??= new Map(heldChats())
  return snapshot
}

function changed(): void {
  snapshot = undefined
  for (const listener of listeners) listener()
}

const choicesOf = (chat: Conversation) =>
  Object.fromEntries(CHOICES.map((key) => [key, chat[key]]))

export function holdMessage(
  chat: Conversation,
  text: string,
  attachments: readonly Attachment[],
  /** Its row in the chat: the real one takes over in place. */
  row?: Pick<UserMessage, 'id' | 'createdAt' | 'command'>,
): void {
  heldChats().set(chat.id, text)
  if (row)
    going.set(chat.id, {
      ...row,
      role: 'user',
      content: text,
      ...(attachments.length > 0 ? { attachments: [...attachments] } : {}),
    })
  returned.delete(chat.id)
  ours.add(chat.id)
  changed()
  const choices = choicesOf(chat)
  try {
    sessionStorage.setItem(
      KEY + chat.id,
      JSON.stringify({
        text,
        choices,
        at: Date.now(),
        whole: {
          text,
          files: attachments.map(({ id, offset }) => ({ id, offset })),
        },
      }),
    )
  } catch {
    return
  }
  if (attachments.length > 0) holdFiles(chat.id, attachments)
}

/**
 * The message that was on its way, out of what stands in the composer after a
 * reload, and what the person has written behind it. Null once they changed
 * the message itself: then it is theirs to send.
 */
export function takeWhole(
  chatId: string,
  text: string,
  attachments: readonly Attachment[],
): Record<
  'message' | 'rest',
  { text: string; attachments: Attachment[] }
> | null {
  let whole:
    | { text: string; files: Pick<Attachment, 'id' | 'offset'>[] }
    | undefined
  try {
    whole = JSON.parse(sessionStorage.getItem(KEY + chatId) ?? '{}').whole
  } catch {
    return null
  }
  if (!whole || (!whole.text && whole.files.length === 0)) return null
  const lead = whole.text ? `${whole.text}\n\n` : ''
  if (text !== whole.text && !text.startsWith(lead)) return null
  // The composer they came back to doesn't know where in the text they stood.
  const mine = whole.files.flatMap(({ id, offset }) =>
    attachments.filter((a) => a.id === id).map((a) => ({ ...a, offset })),
  )
  if (mine.length !== whole.files.length) return null
  const others = attachments.filter((a) => mine.every(({ id }) => id !== a.id))
  const alone = text === whole.text
  return {
    message: { text: whole.text, attachments: mine },
    rest: {
      text: alone ? '' : text.slice(lead.length),
      attachments: shiftOffsets(others, alone ? 0 : -lead.length),
    },
  }
}

/**
 * The files of a chat whose message a reload stopped: the message's own, then
 * those attached for the next one, which stand behind its words now.
 */
export function filesWithNext(
  message: { text: string; files: readonly Attachment[] },
  /** What stands in the composer after the reload. */
  now: { text: string; files: readonly Attachment[] },
): Attachment[] {
  const next = now.files.filter((a) =>
    message.files.every((b) => b.id !== a.id),
  )
  const lead =
    message.text && now.text !== message.text ? message.text.length + 2 : 0
  return [...message.files, ...shiftOffsets(next, lead)]
}

function holdFiles(chatId: string, attachments: readonly Attachment[]): void {
  const kept: KeptFiles = { at: Date.now(), files: [...attachments] }
  void files('readwrite', (store) => store.put(kept, chatId)).catch(
    () => undefined,
  )
}

/**
 * The message did not go out and is its chat's draft again. It stays held
 * until the chat's session has it, words and files: without a session nothing
 * else brings the chat back, and with one, its draft still has to be saved.
 */
export function returnMessage(
  chatId: string,
  now: { text?: string; attachments?: readonly Attachment[] } = {},
): void {
  if (!isMessageHeld(chatId)) return
  returned.add(chatId)
  ours.add(chatId)
  if (going.delete(chatId)) changed()
  mark(chatId, { returned: true })
  keepReturned(chatId, now)
}

/** What the person has changed since in a message that is a draft again. */
export function keepReturned(
  chatId: string,
  change: {
    text?: string
    attachments?: readonly Attachment[]
    /** Where the files stand in the words; else as `attachments` say. */
    places?: DraftPlaces
    chat?: Conversation
  },
): void {
  if (!returned.has(chatId)) return
  const { text, attachments, chat } = change
  if (attachments) holdFiles(chatId, attachments)
  // Beside the words, which change with every key: the files stay stored.
  const places = change.places ?? (attachments && placesOf(attachments))
  if (places) mark(chatId, { places: [...places] })
  // Written on, it is not the message that may have arrived any more.
  const another = text !== undefined && text !== heldText(chatId)
  if (text !== undefined) {
    heldChats().set(chatId, text)
    changed()
  }
  if (text === undefined && !chat) return
  mark(chatId, {
    ...(text === undefined ? {} : { text }),
    ...(another ? { sent: undefined } : {}),
    ...(chat ? { choices: choicesOf(chat) } : {}),
  })
}

export function isReturned(chatId: string): boolean {
  return returned.has(chatId)
}

/** Held by this page, not left behind by one before it. */
export function isOurs(chatId: string): boolean {
  return ours.has(chatId)
}

/** As after a reload, which leaves only what the browser stored. */
export function forgetPageForTests(): void {
  returned.clear()
  ours.clear()
  going.clear()
  held = null
  snapshot = undefined
}

/** It is on its way now, as `entryId`, until `releaseMessage`. */
export function holdSent(chatId: string, entryId: string): void {
  mark(chatId, { started: true, sent: entryId })
}

/** The chat has its session now; the message has not gone out yet. */
export function holdOn(chatId: string): void {
  mark(chatId, { started: true })
}

function mark(chatId: string, as: Record<string, unknown>): void {
  try {
    const stored = sessionStorage.getItem(KEY + chatId)
    if (!stored) return
    const next = JSON.stringify({ ...JSON.parse(stored), ...as })
    // Asked at every change of any chat, and nearly always the same.
    if (next !== stored) sessionStorage.setItem(KEY + chatId, next)
  } catch {
    // Without it only a reload in the middle of the wait loses the message.
  }
}

/** Whether the chat has the entry; undefined when nobody can say. */
export type HasMessage = (
  chatId: string,
  entryId: string,
) => Promise<boolean | undefined>

/** Whether one that a reload left on its way has arrived after all. */
export async function heldArrived(
  { chatId, sent }: HeldMessage,
  hasMessage?: HasMessage,
): Promise<boolean | undefined> {
  if (!sent) return false
  const arrived = await hasMessage?.(chatId, sent)
  if (arrived) releaseMessage(chatId)
  return arrived
}

/**
 * The message a reload kept from going out, once, for a chat that has its
 * session already; null when there is none. `unsure`: it was on its way.
 */
export async function takeHeldMessage(
  chatId: string,
  hasMessage?: HasMessage,
): Promise<{
  text: string
  attachments: Attachment[]
  unsure: boolean
} | null> {
  if (isChatStarting(chatId) || ours.has(chatId)) return null
  const held = heldMessages(true).find((one) => one.chatId === chatId)
  if (!held) return null
  const arrived = held.sent ? await hasMessage?.(chatId, held.sent) : false
  const attachments = arrived ? [] : await heldFiles(chatId)
  // Another view of the chat was faster.
  if (!isMessageHeld(chatId) || ours.has(chatId)) return null
  if (arrived || (!held.text && attachments.length === 0)) {
    releaseMessage(chatId)
    return null
  }
  returnMessage(chatId)
  return { text: held.text, attachments, unsure: arrived === undefined }
}

/** The message is sent, or back in the composer. */
export function releaseMessage(chatId: string): void {
  returned.delete(chatId)
  ours.delete(chatId)
  going.delete(chatId)
  if (!heldChats().delete(chatId)) return
  changed()
  try {
    sessionStorage.removeItem(KEY + chatId)
  } catch {
    // nothing was held then
  }
  void files('readwrite', (store) => store.delete(chatId)).catch(
    () => undefined,
  )
}

/**
 * What has not been sent, oldest first; empty in the ordinary case. Those of
 * chats without a session, or with `started` those that have one, where only
 * a reload leaves a message behind (`takeHeldMessage`).
 */
export function heldMessages(started = false): HeldMessage[] {
  try {
    return Object.keys(sessionStorage)
      .filter((key) => key.startsWith(KEY))
      .map((key) => ({
        ...JSON.parse(sessionStorage.getItem(key) ?? '{}'),
        chatId: key.slice(KEY.length),
      }))
      .filter(
        (held) =>
          typeof held.text === 'string' && Boolean(held.started) === started,
      )
      .sort((a, b) => a.at - b.at)
      .map(({ chatId, text, choices, returned, sent }) => ({
        chatId,
        text,
        choices,
        ...(returned ? { returned } : {}),
        ...(sent ? { sent } : {}),
      }))
  } catch {
    return []
  }
}

/** The files held with `chatId`'s message. */
export async function heldFiles(chatId: string): Promise<Attachment[]> {
  try {
    const found = await files<KeptFiles | undefined>('readonly', (store) =>
      store.get(chatId),
    )
    const stored = found?.files ?? []
    const { places } = JSON.parse(sessionStorage.getItem(KEY + chatId) ?? '{}')
    return places ? placedChips(stored, new Map(places)) : stored
  } catch {
    return []
  }
}

interface KeptFiles {
  at: number
  files: Attachment[]
}

const FORGET_AFTER_MS = 7 * 24 * 60 * 60 * 1000

/** On boot: a tab that was closed takes its messages along, but not their
    files. */
export async function forgetOldFiles(): Promise<void> {
  const [ids, kept] = await Promise.all([
    files<IDBValidKey[]>('readonly', (store) => store.getAllKeys()),
    files<Partial<KeptFiles>[]>('readonly', (store) => store.getAll()),
  ])
  const old = Date.now() - FORGET_AFTER_MS
  for (const [n, id] of ids.entries())
    if ((kept[n]?.at ?? 0) < old)
      await files('readwrite', (store) => store.delete(id))
}

async function files<T>(
  mode: IDBTransactionMode,
  use: (store: IDBObjectStore) => IDBRequest,
): Promise<T> {
  const database = await new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open('iii-starting-chats', 1)
    request.onupgradeneeded = () => request.result.createObjectStore(STORE)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
    request.onblocked = () => reject(new Error('blocked'))
  })
  try {
    return await new Promise<T>((resolve, reject) => {
      const request = use(database.transaction(STORE, mode).objectStore(STORE))
      request.onsuccess = () => resolve(request.result as T)
      request.onerror = () => reject(request.error)
    })
  } finally {
    database.close()
  }
}
