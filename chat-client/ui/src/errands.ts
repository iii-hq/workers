/** What the person gave to an agent, until its answer waits over the field. */

import { useCallback, useSyncExternalStore } from 'react'
import type { Held, Message } from './api'
import { wordsOf } from './message-actions'
import type { ChatModel } from './model'
import { plain } from './plain'
import type { Screen } from './screen'

export interface Errand {
  /** Its chat in the ADE. */
  session: string
  name: string
  conversation: string
  /** The answer comes into this thread, and not into the conversation itself. */
  thread: string | null
  /** What waited there already when it was given: its answer is none of these. */
  before: readonly string[]
  /** `done`: it ended without leaving an answer here. */
  state: 'works' | 'wrote' | 'done' | 'failed'
}

/** Where an agent answers: in the thread of the message, also when the message is what the thread is about. */
export const answersIn = (m: { id: string; thread: string | null; replies: unknown }): string | null =>
  m.thread ?? (m.replies ? m.id : null)

/** The first line of the words, as the worker would name it. */
export const titleOf = (m: Message): string => {
  const line = wordsOf(m)
    .split('\n')
    .map((l) => plain(l).trim())
    .find(Boolean)
  return [...(line ?? '')].slice(0, 80).join('')
}

/**
 * How a chat of the ADE is opened beside this page, or null where a page can not: opened by itself, at an address of its
 * own, it has the same calls, and no workspace that hears them.
 */
export function chatOpener(
  host: Pick<Screen['host'], 'panels' | 'chat'>,
  hash: string,
): ((session: string) => void) | null {
  if (hash.startsWith('#/worker/')) return null
  const { panels, chat } = host
  if (panels?.openScreen)
    return (session) =>
      panels.openScreen?.({
        screen: `chat:${session}`,
        relativeTo: 'ext:chat-client',
        direction: 'right',
        reuseBeside: true,
      })
  if (chat?.openConversation) return (session) => chat.openConversation?.(session)
  return chat?.selectConversation ? (session) => chat.selectConversation?.(session) : null
}

type Place = Pick<Errand, 'conversation' | 'thread'>

const EVERY = 5_000
/** Its answer may be on its way here when its turn is over. */
const LATE = 1_500

interface TurnState {
  status: string
  observing?: boolean
  open_asks?: number
}
/** A chat that waits for something goes on by itself: it is not over. */
const over = (s: TurnState) => ['completed', 'cancelled', 'failed'].includes(s.status) && !s.observing && !s.open_asks

export class Errands {
  #all: readonly Errand[] = []
  #listeners = new Set<() => void>()
  #timer: ReturnType<typeof setTimeout> | undefined
  /** The answers that were counted. */
  #came = new Set<string>()

  constructor(private readonly model: Pick<ChatModel, 'iii' | 'call'>) {}

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener)
    return () => void this.#listeners.delete(listener)
  }
  all = () => this.#all

  #set(all: readonly Errand[]): void {
    this.#all = all
    for (const listener of this.#listeners) listener()
    clearTimeout(this.#timer)
    if (all.some((e) => e.state === 'works')) this.#timer = setTimeout(() => void this.#look(), EVERY)
  }
  #become(session: string, state: Errand['state']): void {
    this.#set(this.#all.map((e) => (e.session === session && e.state === 'works' ? { ...e, state } : e)))
  }

  add(errand: Omit<Errand, 'state'>): void {
    this.#set([...this.#all, { ...errand, state: 'works' }])
  }
  forget(session: string): void {
    this.#set(this.#all.filter((e) => e.session !== session))
  }

  /** What waits in a place for the person to send. */
  async held({ conversation, thread }: Place): Promise<readonly Held[]> {
    const { held } = await this.model.call<{ held: Held[] }>('held::list', {
      conversation,
      ...(thread ? { thread } : {}),
    })
    return held
  }

  /** Something changed where one of them is to answer. It may as well be that a text of another was sent or dropped. */
  async hear(place: Place): Promise<void> {
    const works = (e: Errand) =>
      e.state === 'works' && e.conversation === place.conversation && e.thread === place.thread
    if (!this.#all.some(works)) return
    // Not told, they go on: what became of them is looked at again.
    for (const { id, by } of await this.held(place).catch(() => [])) {
      const may = this.#all.filter((e) => works(e) && !e.before.includes(id) && !this.#came.has(id))
      // Of two with one name the first one that was asked is the first to be done.
      const one = may.find((e) => e.name === by) ?? may[0]
      if (!one) continue
      this.#came.add(id)
      this.#become(one.session, 'wrote')
    }
  }

  /** Whether they still work: one that ended without an answer would be waited for in vain. */
  async #look(): Promise<void> {
    const works = this.#all.filter((e) => e.state === 'works')
    await Promise.all(
      works.map(async ({ session }) => {
        const turn = await this.model.iii
          .call<TurnState>('harness::status', { session_id: session }, { timeoutMs: 10_000 })
          // Not told, it is not said to have ended.
          .catch(() => null)
        if (!turn || !over(turn)) return
        await new Promise((done) => setTimeout(done, LATE))
        const place = this.#all.find((e) => e.session === session)
        if (place) await this.hear(place)
        this.#become(session, turn.status === 'completed' ? 'done' : 'failed')
      }),
    )
    // Nothing changed: it is looked at again all the same.
    this.#set(this.#all)
  }
}

/** Those that belong over the field of a place. A conversation also tells of those that answer in one of its threads. */
export function useErrands(errands: Errands, conversation: string, thread: string | undefined): readonly Errand[] {
  const all = useSyncExternalStore(
    errands.subscribe,
    useCallback(() => errands.all(), [errands]),
  )
  return all.filter((e) => e.conversation === conversation && (thread ? e.thread === thread : true))
}
