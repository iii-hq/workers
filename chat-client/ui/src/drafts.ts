/**
 * What was begun and not sent, by conversation or thread. It belongs to no component: a file goes on uploading, and an
 * edit stays open, while the person looks at another conversation.
 *
 * The words go to the worker when the person pauses, and from there to their other machines; files stay in this tab.
 * What another machine wrote shows here only where nothing was written since the last time both were the same.
 */

import { useCallback, useSyncExternalStore } from 'react'
import type { DraftItem, FileInfo, Message } from './api'
import type { ChatModel } from './model'
import { say } from './say'
import { isPicture, upload } from './transfer'

export interface Pending {
  key: string
  name: string
  mime: string
  size: number
  progress: number
  added: FileInfo | null
  error: string | null
  /** A picture as it will be sent. */
  preview: string | null
}

export interface Draft {
  text: string
  files: readonly Pending[]
  editing: { message: Message; text: string } | null
  /** It was sent while its files were on their way: it goes by itself once they are there. */
  sending: boolean
}

const EMPTY: Draft = { text: '', files: [], editing: null, sending: false }
const drafts = new Map<string, Draft>()
const stops = new Map<string, AbortController>()
const listeners = new Set<() => void>()

/* on the person's other machines */

/** After the last key. Each time is an entry on the server. */
const PAUSE = 2_000
/** Where a draft belongs, by its key: the worker asks for more than that. */
const places = new Map<string, { conversation: string; thread?: string }>()
/** The words that the worker has, too. What differs from them was written here. */
const synced = new Map<string, string>()
const timers = new Map<string, ReturnType<typeof setTimeout>>()
/** When the words of a draft last went out or came back, in steps of `step`. */
const moved = new Map<string, number>()
let step = 0
let save: ((draft: { conversation: string; thread?: string; text: string }) => Promise<unknown>) | null = null

/** Who takes the words to the worker. */
export const savesDrafts = (by: typeof save): void => {
  save = by
}

/** Says where a draft belongs, before anything is written in it. */
export const placeDraft = (key: string, conversation: string, thread?: string): void => {
  places.set(key, { conversation, ...(thread ? { thread } : {}) })
}

const isUnsaved = (key: string) => (drafts.get(key)?.text ?? '') !== (synced.get(key) ?? '')

/** Takes one draft to the worker now: the person paused, or goes elsewhere. */
export async function saveDraft(key: string): Promise<void> {
  clearTimeout(timers.get(key))
  timers.delete(key)
  const place = places.get(key)
  if (!save || !place || !isUnsaved(key)) return
  const { text } = getDraft(key)
  moved.set(key, ++step)
  try {
    await save({ ...place, text })
    synced.set(key, text)
    store(key)
  } catch {
    // It stays in this tab, and goes with the next change or the next connection.
  }
  moved.set(key, ++step)
}

export const saveDrafts = (): void => {
  for (const key of places.keys()) void saveDraft(key)
}

/** Before the worker is asked for its drafts: what moves from then on is newer than its answer. */
export const readingDrafts = (): number => step

/** What the worker has, as of `since`. The field that was written in keeps what is in it. */
export function takeDrafts(items: readonly DraftItem[], since: number): void {
  const there = new Map(items.map((item) => [item.thread ?? item.conversation, item]))
  for (const [key, item] of there) placeDraft(key, item.conversation, item.thread ?? undefined)
  for (const key of places.keys()) {
    const text = there.get(key)?.text ?? ''
    const now = getDraft(key).text
    if ((moved.get(key) ?? 0) > since) continue
    if (now === text) synced.set(key, text)
    else if (!isUnsaved(key) && (text || now.trim())) {
      synced.set(key, text)
      put(key, (d) => ({ ...d, text }))
    }
  }
}

/** Kept over a reload, but not on a computer that is not theirs once the tab is closed. */
const stored = (key: string) => `chat-client:draft:${key}`

type Kept = { text?: unknown; files?: unknown; synced?: unknown }

function read(key: string): Draft {
  let kept: Kept = {}
  try {
    const value: unknown = JSON.parse(sessionStorage.getItem(stored(key)) ?? 'null')
    if (value && typeof value === 'object') kept = value
  } catch {
    // Nothing kept, or nothing of ours.
  }
  const files = Array.isArray(kept.files) ? (kept.files as Partial<Pending>[]) : []
  const text = typeof kept.text === 'string' ? kept.text : ''
  if (typeof kept.synced === 'string') synced.set(key, kept.synced)
  if (!text && files.length === 0) return EMPTY
  return {
    ...EMPTY,
    text,
    files: files.flatMap((f, i) =>
      typeof f?.name === 'string'
        ? [
            {
              key: `kept-${i}`,
              name: f.name,
              mime: String(f.mime ?? ''),
              size: Number(f.size) || 0,
              progress: f.added ? 1 : 0,
              added: f.added ?? null,
              error: f.added ? null : 'Not uploaded before the page was reloaded. Attach it again',
              preview: null,
            },
          ]
        : [],
    ),
  }
}

export function getDraft(key: string): Draft {
  const known = drafts.get(key)
  if (known) return known
  const draft = read(key)
  drafts.set(key, draft)
  return draft
}

/** Changes a draft as the person does. */
export function setDraft(key: string, change: (draft: Draft) => Draft): void {
  const { text } = getDraft(key)
  put(key, change)
  if (getDraft(key).text === text) return
  clearTimeout(timers.get(key))
  timers.set(
    key,
    setTimeout(() => void saveDraft(key), PAUSE),
  )
}

function put(key: string, change: (draft: Draft) => Draft): void {
  const before = getDraft(key)
  const draft = change(before)
  if (draft === before) return
  drafts.set(key, draft)
  for (const file of before.files) {
    if (!draft.files.some((f) => f.key === file.key)) forget(file)
  }
  store(key)
  for (const listener of listeners) listener()
}

function store(key: string): void {
  const draft = getDraft(key)
  try {
    if (draft.text || draft.files.length > 0) {
      const files = draft.files.map(({ name, mime, size, added }) => ({ name, mime, size, added }))
      sessionStorage.setItem(stored(key), JSON.stringify({ text: draft.text, files, synced: synced.get(key) ?? '' }))
    } else sessionStorage.removeItem(stored(key))
  } catch {
    // A browser that keeps nothing: the draft lives as long as the tab.
  }
}

function forget(file: Pending): void {
  stops.get(file.key)?.abort()
  stops.delete(file.key)
  if (file.preview) URL.revokeObjectURL(file.preview)
}

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export const useDraft = (key: string): Draft =>
  useSyncExternalStore(
    subscribe,
    useCallback(() => getDraft(key), [key]),
  )

export const hasDraft = (key: string): boolean => {
  const draft = getDraft(key)
  return draft.text.trim() !== '' || draft.files.length > 0 || draft.editing !== null
}

/** Draws again when any draft begins or ends. */
export const useDrafts = (keys: readonly string[]): string =>
  useSyncExternalStore(subscribe, () => keys.filter(hasDraft).join(' '))

/** Another team or person: nothing of the one before stays. */
export function forgetDrafts(): void {
  for (const timer of timers.values()) clearTimeout(timer)
  for (const map of [timers, places, synced, moved]) map.clear()
  for (const key of [...drafts.keys()]) put(key, () => EMPTY)
}

const uploading = (draft: Draft) => draft.files.some((f) => !f.added && !f.error)

/** The browser asks before a page with files on their way is left. */
const warn = (event: BeforeUnloadEvent) => event.preventDefault()
function guard(): void {
  if ([...drafts.values()].some(uploading)) window.addEventListener('beforeunload', warn)
  else window.removeEventListener('beforeunload', warn)
}

export function addFile(
  model: ChatModel,
  key: string,
  conversation: string,
  thread: string | undefined,
  file: File,
  refused: string | null,
): void {
  const id = `${Date.now()}-${Math.random()}`
  const about = { name: file.name || 'Pasted file', mime: file.type, size: file.size }
  const preview = !refused && isPicture(about) ? URL.createObjectURL(file) : null
  const pending: Pending = { ...about, key: id, progress: 0, added: null, error: refused, preview }
  setDraft(key, (d) => ({ ...d, files: [...d.files, pending] }))
  if (refused) return
  const stop = new AbortController()
  stops.set(id, stop)
  const change = (to: Partial<Pending>) => {
    if (stop.signal.aborted) return
    setDraft(key, (d) => ({ ...d, files: d.files.map((f) => (f.key === id ? { ...f, ...to } : f)) }))
    guard()
    // Sent before its files were there: it goes with the last of them, and waits for the person when one failed.
    const now = getDraft(key)
    if (!now.sending || uploading(now)) return
    if (now.files.some((f) => f.error)) setDraft(key, (d) => ({ ...d, sending: false }))
    else sendDraft(model, key, conversation, thread)
  }
  guard()
  upload(model, conversation, file, (progress) => change({ progress }), stop.signal).then(
    (added) => change({ added, progress: 1 }),
    (error) => change({ error: say(error) }),
  )
}

/** Sends what is written, now or once its files are there. False when there is nothing that can go. */
export function sendDraft(model: ChatModel, key: string, conversation: string, thread: string | undefined): boolean {
  placeDraft(key, conversation, thread)
  const draft = getDraft(key)
  const files = draft.files.flatMap((f) => (f.added ? [f.added] : []))
  if ((!draft.text.trim() && draft.files.length === 0) || draft.files.some((f) => f.error)) return false
  if (uploading(draft)) {
    setDraft(key, (d) => ({ ...d, sending: true }))
    return true
  }
  setDraft(key, (d) => ({ ...d, text: '', files: [], sending: false }))
  model.stoppedTyping(key)
  model.send({ conversation, thread: thread ?? null, text: draft.text.trim(), files })
  return true
}
