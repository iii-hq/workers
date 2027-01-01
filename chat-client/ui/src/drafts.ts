/**
 * What was begun and not sent, by conversation or thread. It belongs to no component: a file goes on uploading, and an
 * edit stays open, while the person looks at another conversation.
 * The words are on the person's other machines as well (draft-sync.ts); files stay in this tab.
 */

import { useCallback, useMemo, useSyncExternalStore } from 'react'
import type { FileInfo, Message, Spoken, Thing } from './api'
import { type Asking, ready as canBeAsked, tidy } from './ask'
import { DraftSync } from './draft-sync'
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
  /** In a thread: the answer also goes to the conversation. Off again once it was sent. */
  also: boolean
  /** The question that goes with the words, to answer by pressing. */
  ask: Asking | null
  /** The words it was made of, and what of them is left in the field: without the card they are put back. */
  askOf: { text: string; left: string } | null
  /** What goes along from the person's other workers, in the order it was put there. */
  things: readonly Thing[]
}

/** A message takes so many along from the person's other workers. */
export const MOST_THINGS = 5
/** Cards beside cards, each once. The newest look of one that is there already takes its place. */
export function besides(there: readonly Thing[], more: readonly Thing[]): readonly Thing[] {
  const same = (a: Thing) => (b: Thing) => a.kind === b.kind && a.id === b.id
  const all = [...there.map((t) => more.find(same(t)) ?? t), ...more.filter((t) => !there.some(same(t)))]
  // Left out without a word, it would be missed only by who reads the message.
  if (all.length > MOST_THINGS) throw new Error(`A message takes up to ${MOST_THINGS} cards. Take one out first.`)
  return all
}

const EMPTY: Draft = {
  text: '',
  files: [],
  editing: null,
  sending: false,
  also: false,
  ask: null,
  askOf: null,
  things: [],
}
const drafts = new Map<string, Draft>()
const stops = new Map<string, AbortController>()
const listeners = new Set<() => void>()

/** The words go to the person's other machines, too. */
const sync = new DraftSync({
  text: (key) => getDraft(key).text,
  put: (key, text) => put(key, (d) => ({ ...d, text })),
  saved: store,
})
export const savesDrafts = sync.saves.bind(sync)
export const placeDraft = sync.place.bind(sync)
export const saveDraft = sync.save.bind(sync)
export const saveDrafts = sync.saveAll.bind(sync)
export const readingDrafts = sync.reading
export const takeDrafts = sync.take.bind(sync)

/** Kept over a reload, but not on a computer that is not theirs once the tab is closed. */
const stored = (key: string) => `chat-client:draft:${key}`

type Kept = {
  text?: unknown
  files?: unknown
  ask?: unknown
  askOf?: unknown
  things?: unknown
  synced?: unknown
  apart?: unknown
}

const isAsking = (value: unknown): value is Asking => {
  const ask = value as Partial<Asking> | null
  return typeof ask?.question === 'string' && Array.isArray(ask.options)
}

const isThing = (value: unknown): value is Thing => {
  const thing = value as Partial<Thing> | null
  return typeof thing?.id === 'string' && typeof thing.kind === 'string'
}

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
  if (typeof kept.synced === 'string') sync.known(key, kept.synced, kept.apart === true)
  const ask = isAsking(kept.ask) ? kept.ask : null
  const things = Array.isArray(kept.things) ? kept.things.filter(isThing) : []
  if (!text && files.length === 0 && !ask && things.length === 0) return EMPTY
  return {
    ...EMPTY,
    text,
    ask,
    askOf: ask ? ((kept.askOf as Draft['askOf'] | undefined) ?? null) : null,
    things,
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
  if (getDraft(key).text !== text) sync.changed(key)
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

/** Whether there is more in it than words. */
export const goesAlong = ({ files, ask, things }: Pick<Draft, 'files' | 'ask' | 'things'>): boolean =>
  files.length > 0 || ask !== null || things.length > 0

function store(key: string): void {
  const draft = getDraft(key)
  try {
    if (draft.text || goesAlong(draft)) {
      const files = draft.files.map(({ name, mime, size, added }) => ({ name, mime, size, added }))
      const { text, ask, askOf, things } = draft
      const kept: Kept = { text, files, ask, askOf, things, synced: sync.synced(key), apart: sync.isApart(key) }
      sessionStorage.setItem(stored(key), JSON.stringify(kept))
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
  return draft.text.trim() !== '' || goesAlong(draft) || draft.editing !== null
}

/** Draws again when any draft begins or ends. */
export const useDrafts = (keys: readonly string[]): string =>
  useSyncExternalStore(subscribe, () => keys.filter(hasDraft).join(' '))

/** The words begun in a conversation and its threads, as this tab has them now: a message that is changed counts, too. */
export const begunIn = (conversation: string): string[] =>
  sync.keysOf(conversation).flatMap((key) => {
    const { text, editing } = getDraft(key)
    return [editing && editing.text !== editing.message.said ? editing.text : '', text].filter((words) => words.trim())
  })

export const useBegunIn = (conversation: string): readonly string[] => {
  // One text for all of them: what is read must be the same until it changes.
  const words = useSyncExternalStore(subscribe, () => JSON.stringify(begunIn(conversation)))
  return useMemo(() => JSON.parse(words) as string[], [words])
}

/** Another team or person: nothing of the one before stays. */
export function forgetDrafts(): void {
  sync.forget()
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
    // Or when what it goes with was changed since, and can not go as it is.
    if (!sendDraft(model, key, conversation, thread)) setDraft(key, (d) => ({ ...d, sending: false }))
  }
  guard()
  upload(model, conversation, file, (progress) => change({ progress }), stop.signal).then(
    (added) => (stop.signal.aborted ? dropFile(model, added) : change({ added, progress: 1 })),
    (error) => change({ error: say(error) }),
  )
}

/** The worker keeps nothing of a file that goes nowhere. One that it can not drop now it drops some day by itself. */
const dropFile = (model: ChatModel, { id }: FileInfo): void => void model.call('file::drop', { id }).catch(() => {})

/** Takes a file out of the field, before it was sent. */
export function takeOut(model: ChatModel, key: string, file: string): void {
  const added = getDraft(key).files.find((f) => f.key === file)?.added
  setDraft(key, (d) => ({ ...d, files: d.files.filter((f) => f.key !== file), sending: false }))
  if (added) dropFile(model, added)
}

/** A file that is with the worker already, as one of its Storage is. */
export function addAdded(key: string, file: FileInfo): void {
  const { name, mime, size } = file
  const there: Pending = {
    key: `added-${file.id}`,
    name,
    mime,
    size,
    progress: 1,
    added: file,
    error: null,
    preview: null,
  }
  setDraft(key, (d) => (d.files.some((f) => f.added?.id === file.id) ? d : { ...d, files: [...d.files, there] }))
}

/** Throws when there is no room for it. */
export const addThing = (key: string, thing: Thing): void =>
  setDraft(key, (d) => ({ ...d, things: besides(d.things, [thing]) }))

/**
 * What was said, at the caret as if it was typed; gives where the caret is then. Into the draft, also while a message is
 * open for change: others have read that one, and its Save would write over it.
 */
export function putWords(key: string, words: string, caret: number): number {
  const { text } = getDraft(key)
  const [before, after] = [text.slice(0, caret), text.slice(caret)]
  const put = before + (/\S$/.test(before) ? ' ' : '') + words
  setDraft(key, (d) => ({ ...d, text: put + (/^\S/.test(after) ? ' ' : '') + after }))
  return put.length + (/^\S/.test(after) ? 1 : 0)
}

/** A message has up to so many letters; the worker refuses more. */
export const MAX_TEXT = 12_000
/** As the worker counts them: an emoji is one, not two. */
export const lengthOf = (text: string) => (text.length > MAX_TEXT ? [...text.trim()].length : text.length)

/** For a text that is too long for a message: it goes as a file, and stays in the field until that is uploaded. */
export async function sendAsFile(
  model: ChatModel,
  key: string,
  conversation: string,
  thread: string | undefined,
): Promise<boolean> {
  const { text } = getDraft(key)
  const file = new File([text], 'message.txt', { type: 'text/plain' })
  const added = await upload(model, conversation, file, () => {}, new AbortController().signal)
  // Written on meanwhile: what is there now is another text.
  if (getDraft(key).text !== text) {
    dropFile(model, added)
    return false
  }
  const about = { name: file.name, mime: file.type, size: file.size }
  const there: Pending = { ...about, key: `text-${Date.now()}`, progress: 1, added, error: null, preview: null }
  setDraft(key, (d) => ({ ...d, text: '', files: [...d.files, there] }))
  return sendDraft(model, key, conversation, thread)
}

/** Sends what is written, now or once its files are there. False when there is nothing that can go. */
export function sendDraft(model: ChatModel, key: string, conversation: string, thread: string | undefined): boolean {
  placeDraft(key, conversation, thread)
  const draft = getDraft(key)
  const files = draft.files.flatMap((f) => (f.added ? [f.added] : []))
  if ((!draft.text.trim() && !goesAlong(draft)) || draft.files.some((f) => f.error)) return false
  if (draft.ask && !canBeAsked(draft.ask)) return false
  if (uploading(draft)) {
    setDraft(key, (d) => ({ ...d, sending: true }))
    return true
  }
  setDraft(key, (d) => ({ ...EMPTY, editing: d.editing }))
  model.stoppedTyping(key)
  model.send({
    conversation,
    thread: thread ?? null,
    also: thread ? draft.also : undefined,
    text: draft.text.trim(),
    files,
    ...(draft.ask ? { ask: tidy(draft.ask) } : {}),
    ...(draft.things.length > 0 ? { things: draft.things } : {}),
  })
  return true
}

/** A voice message goes by itself: what is written stays. "Also send to" is said of the next one that goes, so of this. */
export function sendVoice(
  model: ChatModel,
  key: string,
  conversation: string,
  thread: string | undefined,
  voice: Spoken,
): void {
  const { also } = getDraft(key)
  if (also) setDraft(key, (d) => ({ ...d, also: false }))
  model.send({
    conversation,
    thread: thread ?? null,
    also: thread ? also : undefined,
    text: '',
    files: [],
    voice,
  })
}
