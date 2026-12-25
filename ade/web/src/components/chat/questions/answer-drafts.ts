/**
 * What the person has picked and typed for an open question, kept apart from
 * the chat's unsent message so neither ever takes the other's place.
 *
 * One draft per question card, shared by every view of the chat in this
 * window. It is stored for the next visit, and per window for a reload: two
 * windows never write into each other's draft. It goes only once the harness
 * says the question is closed (`settleDraft`), and what was typed or attached
 * and did not reach the agent comes back for the message.
 */

import type { AskEntry, AskQuestion } from '@/lib/backend/ask-questions'
import type { Attachment } from '@/types/chat'

/** One question's answer in T3 Code's shape, with its files. */
export interface AnswerDraft {
  selectedOptionValues?: readonly string[]
  customAnswer?: string
  files?: readonly Attachment[]
}

/** What the person wrote and attached that the agent never got. */
export interface Unsent {
  text: string
  attachments: Attachment[]
}

export interface QuestionDraft {
  /** The question on screen. */
  index: number
  /** Goes up when the answer box has to show something else than was typed. */
  seed: number
  answers: readonly AnswerDraft[]
  /** The answer or the dismissal is on its way. */
  sending: boolean
  /** Why the last one did not get through. */
  error: string | null
}

type Settled = Pick<AskEntry, 'answers' | 'outcome'>

const NEW_DRAFT: QuestionDraft = {
  index: 0,
  seed: 0,
  answers: [],
  sending: false,
  error: null,
}

const PREFIX = 'iii-question-answer:'

const drafts = new Map<string, QuestionDraft>()
/** Drafts written in this window, a reload ago included. */
const own = new Set<string>()
/** Questions this window knows to be closed, whatever a late read says. */
const closed = new Set<string>()
const listeners = new Set<() => void>()

const sessionPrefix = (sessionId: string) => `${encodeURIComponent(sessionId)}/`

export function draftKey(sessionId: string, questionId: string): string {
  return sessionPrefix(sessionId) + encodeURIComponent(questionId)
}

/** Drafts of questions nobody came back to: the oldest go first. */
const KEPT_DRAFTS = 50

/** One of the browser's stores, under this module's names. It can be switched
 *  off or full; then this window still holds what was written. */
function draftStore(name: 'sessionStorage' | 'localStorage') {
  const attempt = <T>(use: (storage: Storage) => T, otherwise: T): T => {
    try {
      return use(window[name])
    } catch {
      return otherwise
    }
  }
  const keys = () =>
    attempt(
      (storage) =>
        Array.from({ length: storage.length }, (_, at) => storage.key(at) ?? '')
          .filter((each) => each.startsWith(PREFIX))
          .map((each) => each.slice(PREFIX.length)),
      [],
    )
  const get = (key: string) =>
    attempt((storage) => storage.getItem(PREFIX + key), null)
  const remove = (key: string) =>
    attempt((storage) => storage.removeItem(PREFIX + key), undefined)
  const writtenAt = (key: string) => {
    try {
      return Number(JSON.parse(get(key) ?? '{}').at) || 0
    } catch {
      return 0
    }
  }
  return {
    keys,
    get,
    remove,
    set: (key: string, value: string) => {
      const isNew = get(key) === null
      attempt((storage) => storage.setItem(PREFIX + key, value), undefined)
      if (!isNew) return
      const old = keys().sort((a, b) => writtenAt(b) - writtenAt(a))
      for (const each of old.slice(KEPT_DRAFTS)) remove(each)
    },
  }
}

/** This window's, for a reload, then the browser's. */
const windowStore = draftStore('sessionStorage')
const stores = [windowStore, draftStore('localStorage')]

const texts = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((each) => typeof each === 'string') : []

function parseAnswer(value: unknown): AnswerDraft {
  const stored = (value ?? {}) as Partial<Record<keyof AnswerDraft, unknown>>
  return {
    selectedOptionValues: texts(stored.selectedOptionValues),
    customAnswer:
      typeof stored.customAnswer === 'string' ? stored.customAnswer : '',
    files: Array.isArray(stored.files)
      ? stored.files.filter(
          (file: Attachment | null) => file?.id && file.attachmentId,
        )
      : [],
  }
}

function parseStored(raw: string | null): QuestionDraft | null {
  if (!raw) return null
  try {
    const stored = JSON.parse(raw) as Partial<QuestionDraft> | null
    if (!stored || !Array.isArray(stored.answers)) return null
    return {
      ...NEW_DRAFT,
      index: typeof stored.index === 'number' ? stored.index : 0,
      answers: stored.answers.map(parseAnswer),
    }
  } catch {
    return null
  }
}

function load(key: string): QuestionDraft | null {
  for (const store of stores) {
    const stored = parseStored(store.get(key))
    if (!stored) continue
    if (store === windowStore) own.add(key)
    return stored
  }
  return null
}

function save(key: string, { index, answers }: QuestionDraft): void {
  const value = JSON.stringify({
    at: Date.now(),
    index,
    answers: answers.map(({ files, ...answer }) => ({
      ...answer,
      // A stored file comes back by its id; its bytes stay out of here.
      files: (files ?? [])
        .filter((file) => file.attachmentId)
        .map(({ id, name, size, type, attachmentId }) => ({
          id,
          name,
          size,
          type,
          attachmentId,
        })),
    })),
  })
  for (const store of stores) store.set(key, value)
}

function emit(): void {
  for (const listener of [...listeners]) listener()
}

export function subscribeDrafts(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function readDraft(key: string): QuestionDraft {
  const draft = drafts.get(key) ?? load(key) ?? NEW_DRAFT
  drafts.set(key, draft)
  return draft
}

export function writeDraft(key: string, patch: Partial<QuestionDraft>): void {
  const next = { ...readDraft(key), ...patch }
  drafts.set(key, next)
  own.add(key)
  save(key, next)
  emit()
}

/** Replace one question's answer; `reseed` when the box shows an older one. */
export function writeAnswer(
  key: string,
  index: number,
  answer: AnswerDraft,
  reseed = false,
): void {
  const { answers, seed } = readDraft(key)
  const next = Array.from(
    { length: Math.max(answers.length, index + 1) },
    (_, at) => answers[at] ?? {},
  )
  next[index] = answer
  writeDraft(key, { answers: next, seed: reseed ? seed + 1 : seed })
}

export function isClosed(key: string): boolean {
  return closed.has(key)
}

/**
 * The question is closed: forget its draft, and hand back what did not reach
 * the agent. Once, however many views of the chat ask. A draft another window
 * wrote goes by the stored copy, which is gone when that window settled it.
 */
export function settleDraft(key: string, entry: Settled | undefined): Unsent {
  const stored = load(key)
  const draft = own.has(key) ? (drafts.get(key) ?? stored) : stored
  dropDraft(key)
  emit()
  return unsentOf(draft ?? NEW_DRAFT, entry)
}

function dropDraft(key: string): void {
  drafts.delete(key)
  own.delete(key)
  closed.add(key)
  for (const store of stores) store.remove(key)
}

/** The drafts kept for a chat's questions, here or in the browser. */
export function draftKeysOf(sessionId: string): string[] {
  const names = [...drafts.keys(), ...stores.flatMap((store) => store.keys())]
  const prefix = sessionPrefix(sessionId)
  return [...new Set(names)].filter((key) => key.startsWith(prefix))
}

/** The chat was deleted, and its questions with it. */
export function forgetDraftsOf(sessionId: string): void {
  for (const key of draftKeysOf(sessionId)) dropDraft(key)
}

/** The question on screen; a stored position can be past a shorter card. */
export function shownIndex(
  draft: QuestionDraft,
  questions: readonly AskQuestion[],
): number {
  return Math.max(0, Math.min(draft.index, questions.length - 1))
}

/** A half-written answer to a question that closed without it. */
function unsentOf(draft: QuestionDraft, entry: Settled | undefined): Unsent {
  const sent = entry?.outcome === 'not_delivered' ? undefined : entry?.answers
  const got = new Set(
    sent?.flatMap(({ attachments }) =>
      (attachments ?? []).map((block) => block.attachment_id),
    ),
  )
  return {
    text: draft.answers
      .map(({ customAnswer }) => customAnswer?.trim() ?? '')
      .filter((text, at) => text && text !== sent?.[at]?.other?.trim())
      .join('\n\n'),
    attachments: draft.answers
      .flatMap(({ files }) => files ?? [])
      .filter((file) => !file.attachmentId || !got.has(file.attachmentId)),
  }
}

/** What a reload leaves: the stored copies, and nothing else. */
export function reloadDraftsForTests(): void {
  drafts.clear()
  own.clear()
  closed.clear()
  listeners.clear()
}
