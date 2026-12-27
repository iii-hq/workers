/**
 * New chats that were begun with the same words on several days, to offer a
 * schedule for them. Only what the person typed and sent by hand, and only in
 * this browser: neither the engine nor an agent gets it. The words themselves
 * are kept once there is something to offer; before that, a hash and the days.
 */
import { browserListState } from '@/lib/browser-list-state'
import { shortHash } from '@/lib/new-chat-rows'

const STORAGE_KEY = 'iii-asked-again'
const DAY_MS = 86_400_000
/** Forgotten when it was not asked for this long. */
const KEPT_MS = 60 * DAY_MS
const MAX_KEPT = 100
/** Shorter ones ("go on") mean another thing each time, and a long text is
 *  not a request somebody repeats. */
const MIN_LENGTH = 12
const MAX_LENGTH = 300
/** On so many days before it is worth a word. */
const DAYS = 3

interface Asked {
  /** Not before it was asked on enough days. */
  words?: string
  /** The project's folder, hashed: it is offered there only. */
  folder: string
  /** The days it was asked on, as days since 1970 where the person is. */
  days: number[]
  /** When it was asked last. */
  at: number
  /** A schedule was asked for: nothing left to offer. */
  done?: true
}
type AllAsked = Readonly<Record<string, Asked>>

/** What a click on the offer puts into the composer. */
export const schedulePrompt = (words: string) =>
  `Set up a schedule that does this by itself, and ask me how often:\n\n${words}`

/** The same words, however they were spaced, cased or ended. */
const same = (text: string) =>
  text
    .toLowerCase()
    .replace(/\s+/g, ' ')
    .trim()
    .replace(/[\s.!?…]+$/, '')

const dayOf = (now: number) =>
  Math.floor((now - new Date(now).getTimezoneOffset() * 60_000) / DAY_MS)

function parse(raw: unknown): AllAsked {
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw)) return {}
  return Object.fromEntries(
    Object.entries(raw).filter(
      ([, asked]) =>
        typeof asked?.folder === 'string' &&
        Array.isArray(asked.days) &&
        Number.isFinite(asked.at),
    ),
  )
}

const store = browserListState<AllAsked>(
  STORAGE_KEY,
  () => {
    try {
      return parse(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '{}'))
    } catch {
      return {}
    }
  },
  (all) => {
    try {
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(all))
    } catch {
      /* Private mode or a full store: nothing is offered then. */
    }
  },
)

const folderName = (folder: string | null) => shortHash(folder ?? '')

export interface FirstMessage {
  text: string
  /** The project's, or `null` without one. */
  folder: string | null
  /** Typed or pasted, not put there by the page. */
  typed: boolean
  /** With files it is about them, and they are others each time. */
  withFiles: boolean
}

/** Notes the first message of a new chat, sent by the person's own hand. */
export function rememberAsked(
  { text, folder, typed, withFiles }: FirstMessage,
  now = Date.now(),
): void {
  const where = folderName(folder)
  const sent = same(text)
  // More than the words alone, and about a schedule: it was asked for.
  const made = (asked: Asked) =>
    asked.words !== undefined &&
    asked.folder === where &&
    sent !== same(asked.words) &&
    sent.includes(same(asked.words)) &&
    sent.includes('schedule')
  if (Object.values(store.read()).some(made)) {
    store.update((all) =>
      Object.fromEntries(
        Object.entries(all).map(([key, asked]) => {
          if (!made(asked)) return [key, asked]
          const { words: _words, ...rest } = asked
          return [key, { ...rest, at: now, done: true }]
        }),
      ),
    )
    return
  }
  const words = text.trim()
  const name = same(words)
  if (!typed || withFiles || words.startsWith('/')) return
  if (name.length < MIN_LENGTH || words.length > MAX_LENGTH) return
  const key = shortHash(`${where} ${name}`)
  store.update((all) => {
    const before = all[key]
    const day = dayOf(now)
    const days = [...new Set([...(before?.days ?? []), day])].slice(-DAYS * 4)
    const next: Asked = {
      folder: where,
      days,
      at: now,
      ...(before?.done ? { done: true } : days.length >= DAYS ? { words } : {}),
    }
    const kept = Object.entries({ ...all, [key]: next })
      .filter(([, asked]) => now - asked.at < KEPT_MS)
      .sort(([, a], [, b]) => a.at - b.at)
    return Object.fromEntries(kept.slice(-MAX_KEPT))
  })
}

export interface AskedAgain {
  key: string
  words: string
  /** On how many days. */
  days: number
}

/** What was asked in this project on several days, the last asked first. */
export function askedAgain(
  all: AllAsked,
  folder: string | null,
  now: number,
): AskedAgain[] {
  const where = folderName(folder)
  return Object.entries(all)
    .filter(([, asked]) => asked.folder === where && now - asked.at < KEPT_MS)
    .sort(([, a], [, b]) => b.at - a.at)
    .flatMap(([key, { words, days, done }]) =>
      words && !done ? [{ key, words, days: days.length }] : [],
    )
}

export const useAllAsked = (): AllAsked => store.use()
