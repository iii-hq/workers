/**
 * Chats that were written but never sent. They have no session, so nothing on
 * the server holds them: this browser keeps each one, with what it was set up
 * to run on, until it is sent or discarded.
 *
 * One storage key per chat: two tabs writing different chats never overwrite
 * each other's. Attached files are only named in here; their bytes lie in
 * `unsent-files.ts`.
 */
import { newSessionId } from '@/lib/session-id'
import type { Attachment, Conversation } from '@/types/chat'
import { rawLocalStorage } from './engines'
import { isKept, markKept } from './unsent-files'

const KEY_PREFIX = 'iii-unsent-chat:'
/** The single slot the text of the one new chat lived in before. */
const LEGACY_TEXT_KEY = 'iii-chat-new-draft'

/** What a new chat is set up with before its first send. */
const CHOICES = [
  'model',
  'thinkingLevel',
  'speed',
  'workingDir',
  'noProject',
  'projectId',
  'harness',
  'agentProfile',
  'systemPrompt',
  'skills',
  'memoryBank',
  'sessionMetadata',
] as const satisfies readonly (keyof Conversation)[]

type UnsentChoices = Partial<Pick<Conversation, (typeof CHOICES)[number]>>

export interface UnsentChat extends UnsentChoices {
  id: string
  text: string
  createdAt: number
  title?: string
  titleManual?: boolean
  /** The text is still the words a page opened it with. */
  placedDraft?: true
  /** Its attached files, without their bytes. */
  files?: Attachment[]
}

/** Each record as this tab last read or wrote it, to tell when another did. */
const seen = new Map<string, string | null>()
/** Chats the browser had no room for: they last as long as the tab. */
const onlyInTab = new Set<string>()

export const isOnlyInTab = (id: string): boolean => onlyInTab.has(id)

/** Whether this tab knows of a record for the chat. */
export const isRemembered = (id: string): boolean => Boolean(seen.get(id))

/**
 * Nothing the person wrote has gone out yet. A notice is no message of theirs:
 * a first send that failed leaves one, and the chat is still unsent.
 */
export function isUnsent(
  conversation: Pick<Conversation, 'draft' | 'messages'>,
): boolean {
  return (
    conversation.draft === true &&
    !conversation.messages.some((message) => message.role === 'user')
  )
}

/** What an unsent chat holds: what was typed, else what it opened with. */
export function unsentText(
  conversation: Pick<Conversation, 'draftText' | 'placedDraft'>,
  live: string | undefined,
): string {
  if (live !== undefined) return live
  return conversation.placedDraft ? '' : (conversation.draftText ?? '')
}

/** The record for a draft; `live` is what was typed in this tab, if anything. */
export function unsentChatOf(
  conversation: Conversation,
  live: string | undefined,
): UnsentChat {
  const choices: Record<string, unknown> = {}
  for (const key of CHOICES) {
    if (conversation[key] !== undefined) choices[key] = conversation[key]
  }
  const files = (conversation.draftAttachments ?? [])
    .filter(isKept)
    .map(({ file: _file, dataUrl: _dataUrl, ...named }) => named)
  return {
    ...(choices as UnsentChoices),
    id: conversation.id,
    text: live ?? conversation.draftText ?? '',
    createdAt: conversation.createdAt,
    ...(conversation.placedDraft && live === undefined
      ? { placedDraft: true }
      : {}),
    ...(conversation.titleManual
      ? { title: conversation.title, titleManual: true }
      : {}),
    ...(files.length > 0 ? { files } : {}),
  }
}

/** A kept chat as a conversation again, over a fresh blank one. */
export function unsentConversation(
  blank: Conversation,
  { text, files, ...kept }: UnsentChat,
): Conversation {
  if (files) markKept(files)
  return {
    ...blank,
    // The chat's own choice, also where it made none.
    noProject: undefined,
    placedDraft: undefined,
    ...kept,
    draftText: text,
    draftAttachments: files?.length ? files : undefined,
    updatedAt: kept.createdAt,
  }
}

/** A stored record, or `null` for anything that is not one. */
function parseUnsentChat(raw: string | null): UnsentChat | null {
  if (!raw) return null
  try {
    const value = JSON.parse(raw) as Partial<UnsentChat> | null
    if (!value || typeof value !== 'object') return null
    if (typeof value.id !== 'string' || typeof value.text !== 'string')
      return null
    if (typeof value.createdAt !== 'number') return null
    return value as UnsentChat
  } catch {
    return null
  }
}

/** Every unsent chat this browser keeps, the newest first. */
export function loadUnsentChats(): UnsentChat[] {
  try {
    const chats: UnsentChat[] = []
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i)
      if (!key?.startsWith(KEY_PREFIX)) continue
      const raw = localStorage.getItem(key)
      const chat = parseUnsentChat(raw)
      if (!chat) continue
      seen.set(chat.id, raw)
      chats.push(chat)
    }
    return chats.sort((a, b) => b.createdAt - a.createdAt)
  } catch {
    return []
  }
}

/** IndexedDB holds files for every engine. Protect every chat's files when
 * sweeping, even on home. Read keys only, never another engine's records. */
export function unsentChatIds(): Set<string> | null {
  try {
    const store = rawLocalStorage()
    if (!store) return null
    const ids = new Set<string>()
    for (let i = 0; i < store.length; i++) {
      const key = store.key(i)?.replace(/^iii-engine:[^:]+:/, '')
      if (key?.startsWith(KEY_PREFIX)) ids.add(key.slice(KEY_PREFIX.length))
    }
    return ids
  } catch {
    // Without a list we cannot tell which files are still in use.
    return null
  }
}

/** One chat's record, as it is stored now. */
export function loadUnsentChat(id: string): UnsentChat | null {
  try {
    return parseUnsentChat(localStorage.getItem(KEY_PREFIX + id))
  } catch {
    return null
  }
}

/** Write a record, or remove the one of a chat with nothing in it. */
function store(chat: UnsentChat): void {
  const key = KEY_PREFIX + chat.id
  const holdsSomething =
    (!chat.placedDraft && chat.text.trim() !== '') || chat.files?.length
  if (!holdsSomething) {
    localStorage.removeItem(key)
    seen.set(chat.id, null)
    return
  }
  const raw = JSON.stringify(chat)
  localStorage.setItem(key, raw)
  seen.set(chat.id, raw)
}

/** Run a write; `false` when the browser has no room or keeps nothing. */
function kept(id: string, write: () => void): boolean {
  try {
    write()
    onlyInTab.delete(id)
    return true
  } catch {
    onlyInTab.add(id)
    return false
  }
}

/**
 * Keep what the person wrote or attached here. Another tab's words that this
 * one has not heard of are never written over: they become a chat of their own.
 */
export function keepWritten(chat: UnsentChat): boolean {
  return kept(chat.id, () => {
    const current = localStorage.getItem(KEY_PREFIX + chat.id)
    const theirs = seen.has(chat.id) ? parseUnsentChat(current) : null
    if (
      theirs?.text.trim() &&
      current !== seen.get(chat.id) &&
      !chat.text.includes(theirs.text.trim())
    )
      store({ ...theirs, id: newSessionId(), files: undefined })
    store(chat)
  })
}

/**
 * Keep a change of what the chat is set up with. Words and files another tab
 * wrote stay as they are, and a chat it sent or discarded stays gone.
 */
export function keepChoices(chat: UnsentChat): boolean {
  return kept(chat.id, () => {
    const current = localStorage.getItem(KEY_PREFIX + chat.id)
    if (current === null && isRemembered(chat.id)) return
    const theirs =
      current === seen.get(chat.id) ? null : parseUnsentChat(current)
    if (!theirs) {
      store(chat)
      return
    }
    const { text, files, placedDraft } = theirs
    // Not `store`: this tab still has to follow their words.
    const merged = { ...chat, text, files, placedDraft }
    localStorage.setItem(KEY_PREFIX + chat.id, JSON.stringify(merged))
  })
}

/** Sent or discarded: it must not come back. */
export function forgetUnsentChat(id: string): void {
  onlyInTab.delete(id)
  seen.delete(id)
  try {
    localStorage.removeItem(KEY_PREFIX + id)
  } catch {
    /* A blocked store holds nothing to remove. */
  }
}

/** The text from before unsent chats were kept one by one. */
export function loadLegacyUnsentText(): string {
  try {
    return localStorage.getItem(LEGACY_TEXT_KEY) ?? ''
  } catch {
    return ''
  }
}

export function forgetLegacyUnsentText(): void {
  try {
    localStorage.removeItem(LEGACY_TEXT_KEY)
  } catch {
    /* A blocked store holds nothing to remove. */
  }
}

/** Hear that another tab of this browser changed an unsent chat's record. */
export function subscribeUnsentChats(
  onChange: (id: string) => void,
): () => void {
  const onStorage = (event: StorageEvent) => {
    if (!event.key?.startsWith(KEY_PREFIX)) return
    onChange(event.key.slice(KEY_PREFIX.length))
  }
  window.addEventListener('storage', onStorage)
  return () => window.removeEventListener('storage', onStorage)
}

/** The record is as this tab last read or wrote it. */
export function isHeard(id: string): boolean {
  try {
    return localStorage.getItem(KEY_PREFIX + id) === (seen.get(id) ?? null)
  } catch {
    return true
  }
}

/** Take a record another tab wrote as heard; `null` when it is gone. */
export function hearUnsentChat(id: string): UnsentChat | null {
  try {
    const raw = localStorage.getItem(KEY_PREFIX + id)
    seen.set(id, raw)
    return parseUnsentChat(raw)
  } catch {
    return null
  }
}
