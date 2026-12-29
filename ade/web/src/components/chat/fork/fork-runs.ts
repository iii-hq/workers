import { useSyncExternalStore } from 'react'
import { type ForkRequest, forkChat } from '@/lib/backend/fork-chat'
import { newMessageId } from '@/lib/session-id'

/**
 * The forks this tab is making. A chat's view can go while its copy is being
 * made (another chat is opened, a phone's menu closes), so what runs is known
 * here and not there.
 *
 * The words behind `/fork` have a place of their own until the copy has them:
 * the composer's draft is the person's to go on writing in. They outlive a
 * reload together with the request's key, so asking again after one answers
 * the same copy. One `/fork` of a chat runs at a time.
 */
interface Run {
  reply: string
  made: Promise<string>
}
const runs = new Map<string, Map<string, Run>>()
const listeners = new Set<() => void>()
const NONE: readonly string[] = []
const replies = new Map<string, readonly string[]>()

function changed(chat: string): void {
  const now = [...(runs.get(chat)?.values() ?? [])].map((run) => run.reply)
  if (now.length > 0) replies.set(chat, now)
  else replies.delete(chat)
  for (const listener of [...listeners]) listener()
}

/** The replies of `chat` a copy is being made of right now. */
export function useForking(chat: string): readonly string[] {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => replies.get(chat) ?? NONE,
    () => NONE,
  )
}

/** A `/fork` nobody answered yet. */
interface Unanswered {
  key: string
  words: string
  /** The reply it was asked at: later the same words mean another copy. */
  reply: string
  askedAt: number
  /** The words are back in the composer: only the key still counts. */
  shown?: true
}

/** A tab the browser brings back days later makes no copy by itself. */
const ASK_AGAIN_MS = 10 * 60_000

const slot = (chat: string) => `iii.fork.${chat}`

function kept(chat: string): Unanswered | null {
  try {
    const found = JSON.parse(sessionStorage.getItem(slot(chat)) ?? 'null')
    return typeof found?.key === 'string' && typeof found.words === 'string'
      ? found
      : null
  } catch {
    return null
  }
}

function keep(chat: string, unanswered: Unanswered | null): void {
  try {
    if (unanswered) {
      sessionStorage.setItem(slot(chat), JSON.stringify(unanswered))
    } else sessionStorage.removeItem(slot(chat))
  } catch {
    // Private windows: the words are kept as long as the page is.
  }
}

/**
 * The `/fork` of `chat` this page was reloaded under, once: whoever takes it
 * asks again, or brings the words back where that is too long ago.
 */
export function takeLeftFork(
  chat: string,
): { words: string; reply: string; askAgain: boolean } | null {
  const left = kept(chat)
  if (!left || left.shown || commandOf(chat)) return null
  keep(chat, { ...left, shown: true })
  const { words, reply, askedAt } = left
  return { words, reply, askAgain: Date.now() - askedAt < ASK_AGAIN_MS }
}

/** The `/fork` of `chat` being made in this tab. */
function commandOf(chat: string): string | undefined {
  return [...(runs.get(chat)?.keys() ?? [])].find((of) => of.startsWith('/'))
}

/**
 * Forks `chat` at `entryId`, or at its last finished reply with `words` for
 * the copy's composer. The same again, while it runs, is the same fork
 * (`joined`: whoever asked first says how it failed); a `/fork` with other
 * words then is none (null). `reply` is where the page says that it runs.
 */
export function startFork(
  chat: string,
  { entryId, words = '', reply }: ForkRequest & { reply: string },
): { made: Promise<string>; joined: boolean } | null {
  const of = entryId ?? `/${words}`
  const same = runs.get(chat)?.get(of)
  if (same) return { made: same.made, joined: true }
  let key = newMessageId()
  let left: Unanswered | null = null
  if (!entryId) {
    if (commandOf(chat)) return null
    const before = kept(chat)
    if (before?.words === words && before.reply === reply) key = before.key
    if (words) left = { key, words, reply, askedAt: Date.now() }
    keep(chat, left)
  }
  const made = forkChat(chat, { entryId, words, key })
  const running = runs.get(chat) ?? new Map<string, Run>()
  running.set(of, { reply, made })
  runs.set(chat, running)
  changed(chat)
  const over = (unanswered: Unanswered | null) => {
    if (!entryId) keep(chat, unanswered)
    running.delete(of)
    changed(chat)
  }
  made.then(
    () => over(null),
    () => over(left && { ...left, shown: true }),
  )
  return { made, joined: false }
}

/** Tests: every one starts with none running. */
export function forgetForksForTests(): void {
  runs.clear()
  replies.clear()
}
