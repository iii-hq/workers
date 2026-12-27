/**
 * The chat as this browser tab knows it: one copy, one observer and one set of reads, shared by every pane, the
 * notices and the command palette. The worker keeps the truth; this only follows it.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { useCallback, useSyncExternalStore } from 'react'
import type {
  Ask,
  ChatEvent,
  Conversation,
  Machine,
  Message,
  MessagePage,
  Person,
  PersonRef,
  Status,
} from './api'
import { merge, withEvent } from './order'

const PAGE = 50
/** Somebody who wrote this long ago is not writing any more. */
const TYPING_FOR = 6_000
const TYPING_EVERY = 3_000

export interface Talk {
  messages: readonly Message[]
  moreBefore: boolean
  moreAfter: boolean
  /** The last message read when it was opened: the line "New" stays under it while it is on screen. */
  newAfter: number
  loading: boolean
  error: string | null
  /** The message to bring into view, from a search or a notice. */
  focus: { id: string; n: number } | null
}

export interface Thread {
  root: Message | null
  replies: readonly Message[]
  loading: boolean
  error: string | null
}

export interface State {
  status: Status | null
  /** The worker itself does not answer. */
  problem: string | null
  conversations: readonly Conversation[] | null
  people: readonly Person[]
  machines: readonly Machine[]
  waiting: readonly Ask[]
  talks: Readonly<Record<string, Talk>>
  threads: Readonly<Record<string, Thread>>
  /** Who writes, by conversation or thread. */
  typing: Readonly<Record<string, readonly { person: PersonRef; until: number }[]>>
  /** Shown once, right after it was made. */
  recovery: string | null
}

const EMPTY_TALK: Talk = {
  messages: [],
  moreBefore: false,
  moreAfter: false,
  newAfter: 0,
  loading: true,
  error: null,
  focus: null,
}

const lastSeq = (messages: readonly Message[]) => messages.reduce((most, m) => Math.max(most, m.seq), 0)

/** What comes while somebody looks is not new to them, and who writes has read what was there. */
export function seen(before: Talk, now: Talk, watched: boolean): Talk {
  const old = lastSeq(before.messages)
  const mine = now.messages.some((m) => m.mine && m.seq > old && !m.happened)
  const newAfter = mine || (watched && old <= before.newAfter) ? lastSeq(now.messages) : now.newAfter
  return newAfter === now.newAfter ? now : { ...now, newAfter }
}

type Arrived = Extract<ChatEvent, { type: 'arrived' }>

export class ChatModel {
  #state: State = {
    status: null,
    problem: null,
    conversations: null,
    people: [],
    machines: [],
    waiting: [],
    talks: {},
    threads: {},
    typing: {},
    recovery: null,
  }
  #listeners = new Set<() => void>()
  #arrived = new Set<(event: Arrived) => void>()
  #stop: (() => void) | null = null
  #lists: Promise<void> | null = null
  #listsAgain = false
  #typed = new Map<string, number>()
  #focus = 0
  /** What the panes show now, so that nobody is told of what they are looking at. */
  #watched = new Map<symbol, string>()

  constructor(readonly iii: ExtensionIii) {}

  get state(): State {
    return this.#state
  }

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener)
    if (!this.#stop) this.#start()
    return () => {
      this.#listeners.delete(listener)
      // A page that is replaced by the next one keeps what was read.
      setTimeout(() => {
        if (this.#listeners.size === 0) {
          this.#stop?.()
          this.#stop = null
        }
      }, 1_000)
    }
  }

  onArrived(listener: (event: Arrived) => void): () => void {
    this.#arrived.add(listener)
    return () => this.#arrived.delete(listener)
  }

  /** Says a pane shows this conversation; the return value says it no longer does. */
  watch(key: string): () => void {
    const id = Symbol(key)
    this.#watched.set(id, key)
    return () => this.#watched.delete(id)
  }

  isWatched(key: string): boolean {
    return document.hasFocus() && [...this.#watched.values()].includes(key)
  }

  /** Calls a function of this worker by the rest of its name, such as `message::send`. */
  call<T = unknown>(name: string, payload: Record<string, unknown> = {}): Promise<T> {
    return this.iii.call<T>(`chat-client::${name}`, payload, { timeoutMs: 90_000 })
  }

  /** Calls the worker that knows who is on the team. */
  identity<T = unknown>(name: string, payload: Record<string, unknown> = {}): Promise<T> {
    return this.iii.call<T>(`identity::${name}`, payload, { timeoutMs: 60_000 })
  }

  #set(change: Partial<State>): void {
    this.#state = { ...this.#state, ...change }
    for (const listener of this.#listeners) listener()
  }

  #start(): void {
    const target = 'iii::chat-client-ui::events'
    const off = this.iii.on<ChatEvent>(target, (event) => this.#hear(event))
    const unobserve = this.iii.observe('chat-client::on-event', `${target}::${this.iii.browserId}`)
    const again = () => {
      if (document.visibilityState === 'visible') void this.refresh()
    }
    // What was said while the connection was away was not heard.
    let away = false
    const connection = this.iii.addConnectionStateListener((state) => {
      if (state !== 'connected') away = true
      else if (away) {
        away = false
        void this.refresh()
      }
    })
    document.addEventListener('visibilitychange', again)
    this.#stop = () => {
      off()
      unobserve()
      connection()
      document.removeEventListener('visibilitychange', again)
    }
    void this.refresh()
  }

  /** Reads everything on screen again. */
  refresh = async (): Promise<void> => {
    try {
      const status = await this.call<Status>('status')
      this.#set({ status, problem: null })
      if (status.stage === 'ready') await this.#ready()
    } catch (error) {
      this.#set({ problem: errorMessage(error) })
    }
  }

  async #ready(): Promise<void> {
    await this.#readLists()
    const { talks, threads } = this.#state
    await Promise.all([
      ...Object.keys(talks).map((id) => this.#reread(id)),
      ...Object.keys(threads).map((id) => this.openThread(id)),
    ])
  }

  #hear(event: ChatEvent): void {
    switch (event.type) {
      case 'status': {
        const before = this.#state.status
        this.#set({ status: event.status, problem: null })
        const team = (status: Status | null) => `${status?.team?.id} ${status?.team?.name} ${status?.stage}`
        if (team(before) === team(event.status)) break
        if (event.status.stage === 'ready') void this.#ready()
        else if (before?.stage === 'ready' && !event.status.team) this.#forget()
        break
      }
      case 'lists':
        void this.#readLists()
        break
      case 'messages':
        this.#take(event)
        break
      case 'reload':
        void this.#reread(event.conversation)
        for (const [id, thread] of Object.entries(this.#state.threads)) {
          if (thread.root?.conversation === event.conversation) void this.openThread(id)
        }
        break
      case 'typing':
        this.#typing(event.thread ?? event.conversation, event.person)
        break
      case 'arrived':
        for (const listener of this.#arrived) listener(event)
        break
    }
  }

  #forget(): void {
    this.#set({ conversations: null, people: [], machines: [], waiting: [], talks: {}, threads: {}, typing: {} })
  }

  /** Conversations, people and machines, once for any number of changes in a row. */
  #readLists(): Promise<void> {
    if (this.#lists) {
      this.#listsAgain = true
      return this.#lists
    }
    const read = async () => {
      do {
        this.#listsAgain = false
        try {
          const [conversations, people, machines] = await Promise.all([
            this.call<{ conversations: Conversation[] }>('conversation::list'),
            this.call<{ people: Person[] }>('person::list'),
            this.call<{ machines: Machine[]; waiting: Ask[] }>('machine::list'),
          ])
          this.#set({ ...conversations, ...people, ...machines })
        } catch (error) {
          if (errorCode(error) !== 'NOT_READY') this.#set({ problem: errorMessage(error) })
        }
      } while (this.#listsAgain)
    }
    this.#lists = read().finally(() => {
      this.#lists = null
    })
    return this.#lists
  }

  #take(event: Extract<ChatEvent, { type: 'messages' }>): void {
    const talk = this.#state.talks[event.conversation]
    const talks = talk
      ? { ...this.#state.talks, [event.conversation]: seen(talk, withEvent(talk, event), this.isWatched(event.conversation)) }
      : this.#state.talks
    let threads = this.#state.threads
    for (const [id, thread] of Object.entries(threads)) {
      const root = event.messages.find((m) => m.id === id) ?? thread.root
      const replies = merge(
        thread.replies,
        event.messages.filter((m) => m.thread === id),
        event.gone,
      )
      if (root !== thread.root || replies !== thread.replies) {
        threads = { ...threads, [id]: { ...thread, root, replies } }
      }
    }
    let typing = this.#state.typing
    for (const m of event.messages) {
      const key = m.thread ?? m.conversation
      if (typing[key]?.some((t) => t.person.name === m.person.name)) {
        typing = { ...typing, [key]: typing[key].filter((t) => t.person.name !== m.person.name) }
      }
    }
    this.#set({ talks, threads, typing })
  }

  #typing(key: string, person: PersonRef): void {
    const now = Date.now()
    const others = (this.#state.typing[key] ?? []).filter((t) => t.person.name !== person.name && t.until > now)
    this.#set({ typing: { ...this.#state.typing, [key]: [...others, { person, until: now + TYPING_FOR }] } })
    setTimeout(() => {
      const left = (this.#state.typing[key] ?? []).filter((t) => t.until > Date.now())
      if (left.length !== (this.#state.typing[key] ?? []).length) {
        this.#set({ typing: { ...this.#state.typing, [key]: left } })
      }
    }, TYPING_FOR + 50)
  }

  #talk(id: string, change: Partial<Talk>): void {
    const talk = this.#state.talks[id] ?? EMPTY_TALK
    this.#set({ talks: { ...this.#state.talks, [id]: { ...talk, ...change } } })
  }

  conversation(id: string): Conversation | undefined {
    return this.#state.conversations?.find((c) => c.id === id)
  }

  /** Shows a conversation from its end, or around one message. */
  open = async (id: string, message?: string): Promise<void> => {
    const known = this.#state.talks[id]
    const focus = message ? { id: message, n: ++this.#focus } : null
    if (known && !known.error && (message ? known.messages.some((m) => m.id === message) : !known.moreAfter)) {
      this.#talk(id, { focus, newAfter: this.conversation(id)?.seen ?? known.newAfter })
      return
    }
    this.#talk(id, { loading: true, error: null, newAfter: this.conversation(id)?.seen ?? 0 })
    await this.#read(id, message ? { around: message } : {}, focus)
  }

  /** Back to the newest messages from somewhere in the middle. */
  latest = async (id: string): Promise<void> => {
    this.#talk(id, { newAfter: this.conversation(id)?.seen ?? 0 })
    await this.#read(id, {})
  }

  async #read(id: string, where: Record<string, unknown>, focus: Talk['focus'] = null): Promise<void> {
    try {
      const page = await this.call<MessagePage>('message::list', { conversation: id, limit: PAGE, ...where })
      this.#talk(id, {
        messages: page.messages,
        moreBefore: page.more_before,
        moreAfter: page.more_after,
        loading: false,
        error: null,
        focus,
      })
    } catch (error) {
      this.#talk(id, { loading: false, error: errorMessage(error) })
    }
  }

  /** Reads what is on screen again, without moving it. */
  async #reread(id: string): Promise<void> {
    const talk = this.#state.talks[id]
    if (!talk || talk.loading) return
    if (talk.moreAfter) {
      const middle = talk.messages[Math.floor(talk.messages.length / 2)]
      await this.#read(id, middle ? { around: middle.id, limit: 200 } : {}, talk.focus)
    } else {
      await this.#read(id, { limit: Math.min(200, Math.max(PAGE, talk.messages.length)) }, talk.focus)
    }
  }

  more = async (id: string, side: 'before' | 'after'): Promise<void> => {
    const talk = this.#state.talks[id]
    if (!talk || talk.loading || !(side === 'before' ? talk.moreBefore : talk.moreAfter)) return
    const sent = talk.messages.filter((m) => m.seq > 0)
    const edge = side === 'before' ? sent[0] : sent.at(-1)
    if (!edge) return
    this.#talk(id, { loading: true })
    try {
      const page = await this.call<MessagePage>('message::list', { conversation: id, limit: PAGE, [side]: edge.seq })
      const now = this.#state.talks[id]
      if (!now) return
      this.#talk(id, {
        messages: merge(now.messages, page.messages, []),
        loading: false,
        ...(side === 'before' ? { moreBefore: page.more_before } : { moreAfter: page.more_after }),
      })
    } catch (error) {
      this.#talk(id, { loading: false })
      throw error
    }
  }

  openThread = async (id: string): Promise<void> => {
    const known = this.#state.threads[id]
    const set = (thread: Thread) => this.#set({ threads: { ...this.#state.threads, [id]: thread } })
    if (!known) {
      const root = Object.values(this.#state.talks)
        .flatMap((talk) => talk.messages)
        .find((m) => m.id === id)
      set({ root: root ?? null, replies: [], loading: true, error: null })
    }
    try {
      const { message, replies } = await this.call<{ message: Message | null; replies: Message[] }>('thread::get', {
        message: id,
      })
      set({ root: message, replies, loading: false, error: null })
    } catch (error) {
      const now = this.#state.threads[id]
      set({ root: now?.root ?? null, replies: now?.replies ?? [], loading: false, error: errorMessage(error) })
    }
  }

  /** The page is done with a thread: nothing follows it any more. */
  closeThread(id: string): void {
    const { [id]: _, ...threads } = this.#state.threads
    this.#set({ threads })
  }

  read(id: string): void {
    const conversation = this.conversation(id)
    if (!conversation?.member || conversation.unread === 0) return
    // Shown as read at once; the worker says the same a moment later.
    this.#set({
      conversations: (this.#state.conversations ?? []).map((c) => (c.id === id ? { ...c, unread: 0, mentions: 0 } : c)),
    })
    void this.call('conversation::read', { conversation: id }).catch(() => this.#readLists())
  }

  typing(conversation: string, thread?: string): void {
    const key = thread ?? conversation
    const now = Date.now()
    if (now - (this.#typed.get(key) ?? 0) < TYPING_EVERY) return
    this.#typed.set(key, now)
    void this.call('typing', { conversation, ...(thread ? { thread } : {}) }).catch(() => {})
  }

  /** What was written is sent, so the next word is told at once again. */
  stoppedTyping(key: string): void {
    this.#typed.delete(key)
  }

  setRecovery(recovery: string | null): void {
    this.#set({ recovery })
  }
}

/** The part of the chat a component shows; it draws again only when that part changes. */
export function useChat<T>(model: ChatModel, pick: (state: State) => T): T {
  const read = useCallback(() => pick(model.state), [model, pick])
  return useSyncExternalStore(model.subscribe, read)
}
