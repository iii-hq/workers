/**
 * The chat as this browser tab knows it: one copy, one observer and one set of reads, shared by every pane, the
 * notices and the command palette. The worker keeps the truth; this only follows it.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { errorCode } from '@iii-dev/console-ui/format'
import { useCallback, useSyncExternalStore } from 'react'
import type { Press } from './answers'
import type {
  Ask,
  ChatEvent,
  Conversation,
  DraftItem,
  FileInfo,
  Level,
  Machine,
  Message,
  MessagePage,
  Person,
  PersonRef,
  Prefs,
  Scheduled,
  Section,
  Spoken,
  Status,
  TeamEmoji,
  Thing,
  ThingKind,
  ThreadItem,
} from './api'
import { inside, inTheList, onlyLooks, touches } from './api'
import type { Asking } from './ask'
import { readingDrafts, saveDrafts, savesDrafts, takeDrafts } from './drafts'
import { Errands } from './errands'
import { paint } from './hue'
import { lastSeq, merge, withEvent, withNewer } from './order'
import { Leaving, takenOut } from './out'
import { asMessage, drop, keep, later, load, type Outbound } from './outbox'
import { lastWins, oneAtATime } from './reads'
import { Recorder } from './recorder'
import { say } from './say'
import { uuid } from './uuid'

const PAGE = 50
/** Somebody who wrote this long ago is not writing any more. */
const TYPING_FOR = 6_000
const TYPING_EVERY = 3_000
/** "Is writing" may come after the message it was about. */
const TYPING_LATE = 1_500
/** A connection that is back this soon was never away, for who looks. */
const AWAY_AFTER = 1_500
const SEND_AGAIN = 4_000
/** Who uses the page is active for ten minutes; it is said again after one at the soonest. */
const USED_EVERY = 60_000
const USES = ['pointerdown', 'pointermove', 'keydown', 'wheel'] as const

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
  /** As in [`Talk`]. Null until it was read once. */
  newAfter: number | null
  loading: boolean
  error: string | null
}

export interface State {
  status: Status | null
  /** The worker itself does not answer. */
  problem: string | null
  /** This page reaches the engine of its machine. */
  connected: boolean
  conversations: readonly Conversation[] | null
  /** The parts that the person made of their list. */
  sections: readonly Section[]
  /** Of what the person is told where they chose nothing else. */
  level: Level
  /** How much is new in Activity, up to 100, and how many reminders are due. */
  activity: number
  due: number
  people: readonly Person[]
  /** What the person set for themselves. Null until it was read. */
  prefs: Prefs | null
  machines: readonly Machine[]
  waiting: readonly Ask[]
  talks: Readonly<Record<string, Talk>>
  threads: Readonly<Record<string, Thread>>
  /** The threads this person is in, the last ones answered first. */
  mine: readonly ThreadItem[]
  /** What the person began, on any of their machines, the last first. */
  begun: readonly DraftItem[]
  /** What goes out later: first what did not go, then the next. */
  scheduled: readonly Scheduled[]
  /** Where somebody took this person out, as it was before. */
  out: readonly Conversation[]
  /** What can be added to a message from the other workers on this engine. */
  kinds: readonly ThingKind[]
  /** The emoji that the team added. */
  emoji: readonly TeamEmoji[]
  /** Who writes, by conversation or thread. */
  typing: Readonly<Record<string, readonly { person: PersonRef; until: number }[]>>
  /** Shown once, right after it was made. */
  recovery: string | null
  /** What the panes show now, so that nobody is told of what they are looking at. */
  watched: readonly string[]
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

/**
 * After which message the line "New" stands. What comes while somebody looks is not new to them, and who writes has
 * read what was there.
 */
export function newFrom(
  newAfter: number,
  before: readonly Message[],
  now: readonly Message[],
  watched: boolean,
): number {
  const old = lastSeq(before)
  const mine = now.some((m) => m.mine && m.seq > old && !m.happened)
  return mine || (watched && old <= newAfter) ? Math.max(newAfter, lastSeq(now)) : newAfter
}

/** What a person is told of wherever they are. */
export type News = Extract<ChatEvent, { type: 'arrived' | 'machine' | 'reminded' }>

export class ChatModel {
  #state: State = {
    status: null,
    problem: null,
    connected: true,
    conversations: null,
    sections: [],
    level: 'mentions',
    activity: 0,
    due: 0,
    people: [],
    prefs: null,
    machines: [],
    waiting: [],
    talks: {},
    threads: {},
    mine: [],
    begun: [],
    scheduled: [],
    out: [],
    kinds: [],
    emoji: [],
    typing: {},
    recovery: null,
    watched: [],
  }
  #listeners = new Set<() => void>()
  #news = new Set<(event: News) => void>()
  #personal = new Set<(keys: readonly string[]) => void>()
  #changed = new Set<(conversation: string) => void>()
  #events = new Set<(event: ChatEvent) => void>()
  #leaving = new Leaving()
  #stop: (() => void) | null = null
  #typed = new Map<string, number>()
  #focus = 0
  #watched = new Map<symbol, string>()
  /** What the worker does not have yet, in the order it was written. */
  #outbox = new Map<string, Outbound>()
  /** Another number for each team: what was asked of the one before is not shown on the next. */
  #turn = 0
  /** Another number for each connection: what was asked over an earlier one is not waited for. */
  #line = 0
  #sending = false
  /** When each person's last message came, by where they wrote it. */
  #wrote = new Map<string, number>()
  #again: ReturnType<typeof setTimeout> | undefined
  #used = 0
  /** Another number for each change of the preferences: what was read before one is not shown after it. */
  #chosen = 0
  /** The person said "later" to the recovery code; the list goes on reminding them. */
  #postponed = false
  /** Where the person is and how they read the time: the worker says "tomorrow at 9:00". */
  #clock = { zone: Intl.DateTimeFormat().resolvedOptions().timeZone, hour12: false }

  /** What is said into this device for a message. */
  readonly recorder = new Recorder(this)
  /** What the person's agents were given. */
  readonly errands = new Errands(this)

  constructor(readonly iii: ExtensionIii) {
    savesDrafts((draft) => this.call<{ text: string }>('draft::set', { ...draft }))
  }

  get clock() {
    return this.#clock
  }

  set clock(clock: { zone: string; hour12: boolean }) {
    if (clock.zone === this.#clock.zone && clock.hour12 === this.#clock.hour12) return
    this.#clock = clock
    if (inside(this.#state.status)) void this.#readScheduled()
  }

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

  onNews(listener: (event: News) => void): () => void {
    this.#news.add(listener)
    return () => this.#news.delete(listener)
  }

  /** What the person keeps for themselves changed, by its keys: for a view that shows some of it. See `touches`. */
  onPersonal(listener: (keys: readonly string[]) => void): () => void {
    this.#personal.add(listener)
    return () => this.#personal.delete(listener)
  }

  /** Messages of a conversation are new or changed: for a view that shows some of them. */
  onMessages(listener: (conversation: string) => void): () => void {
    this.#changed.add(listener)
    return () => this.#changed.delete(listener)
  }

  /** All that the worker says: for a view that shows messages from everywhere. */
  onEvent(listener: (event: ChatEvent) => void): () => void {
    this.#events.add(listener)
    return () => this.#events.delete(listener)
  }

  /** Says a pane shows this conversation; the return value says it no longer does. */
  watch(key: string): () => void {
    const id = Symbol(key)
    const say = () => this.#set({ watched: [...this.#watched.values()] })
    this.#watched.set(id, key)
    say()
    return () => {
      this.#watched.delete(id)
      say()
    }
  }

  isWatched(key: string): boolean {
    return document.hasFocus() && this.#state.watched.includes(key)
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
      // The page may be closed next.
      else saveDrafts()
    }
    // What was said while the connection was away was not heard.
    let away: ReturnType<typeof setTimeout> | undefined
    const connection = this.iii.addConnectionStateListener((state) => {
      if (state !== 'connected') {
        away ??= setTimeout(() => this.#set({ connected: false }), AWAY_AFTER)
      } else if (away) {
        clearTimeout(away)
        away = undefined
        this.#line++
        this.#sending = false
        this.#set({ connected: true })
        void this.refresh()
      }
    })
    for (const out of load()) this.#outbox.set(out.id, out)
    document.addEventListener('visibilitychange', again)
    const heard = { capture: true, passive: true }
    for (const use of USES) document.addEventListener(use, this.#use, heard)
    this.#stop = () => {
      off()
      unobserve()
      connection()
      clearTimeout(away)
      clearTimeout(this.#again)
      document.removeEventListener('visibilitychange', again)
      for (const use of USES) document.removeEventListener(use, this.#use, heard)
    }
    void this.refresh()
  }

  /** Reads everything on screen again. */
  refresh = async (): Promise<void> => {
    try {
      this.#stand(await this.call<Status>('status'))
      if (inside(this.#state.status)) await this.#ready()
    } catch (error) {
      this.#set({ problem: say(error) })
    }
  }

  async #ready(): Promise<void> {
    void this.#askCode()
    void this.#send()
    void this.readPrefs().catch(() => {})
    if (document.hasFocus()) this.#use()
    void this.#readDrafts().then(saveDrafts)
    void this.#readScheduled()
    void this.#readEmoji()
    void this.readKinds()
    await this.#readLists()
    const { talks, threads } = this.#state
    await Promise.all([
      ...Object.keys(talks).map((id) => this.#reread(id)),
      ...Object.keys(threads).map((id) => this.openThread(id)),
    ])
  }

  /** False while a worker that starts again finds out where it stood: nobody is taken away from what they write. */
  #stand(status: Status): boolean {
    const before = this.#state.status
    const settled = !before || !inside(before) || !['starting', 'connecting'].includes(status.stage)
    if (settled) {
      const refused = status.stage === 'refused' && before?.stage !== 'refused'
      if (refused || (before && inside(before) && !status.team)) this.#forget()
      else if (before?.team && status.team && before.team.id !== status.team.id) this.#clear()
    }
    this.#set({ status: settled ? status : { ...before, online: false }, problem: null })
    return settled
  }

  #hear(event: ChatEvent): void {
    for (const listener of this.#events) listener(event)
    switch (event.type) {
      case 'status': {
        const before = this.#state.status
        if (!this.#stand(event.status)) break
        if (before?.can.things !== event.status.can.things) void this.readKinds()
        const team = (status: Status | null) =>
          `${status?.team?.id} ${status?.team?.name} ${status?.stage} ${status?.locked}`
        if (team(before) === team(event.status)) break
        if (inside(event.status)) void this.#ready()
        break
      }
      case 'lists':
        void this.#readLists()
        break
      case 'messages':
        this.#leaving.hear(event)
        this.#take(event)
        for (const listener of this.#changed) listener(event.conversation)
        break
      case 'reload':
        for (const listener of this.#changed) listener(event.conversation)
        void this.#reread(event.conversation)
        for (const [id, thread] of Object.entries(this.#state.threads)) {
          if (thread.root?.conversation === event.conversation) void this.openThread(id)
        }
        break
      case 'people':
        this.#know(event.people)
        break
      case 'personal':
        if (inTheList(event.keys)) void this.#readConversations()
        if (touches(event.keys, 'prefs')) void this.readPrefs().catch(() => {})
        if (touches(event.keys, 'draft:')) void this.#readDrafts()
        if (touches(event.keys, 'later:')) void this.#readScheduled()
        for (const listener of this.#personal) listener(event.keys)
        break
      case 'emoji':
        void this.#readEmoji()
        break
      case 'reminded':
        // It is due now, though nothing was changed.
        void this.#readConversations()
        for (const listener of this.#personal) listener([`remind:${event.item.id}`])
        for (const listener of this.#news) listener(event)
        break
      case 'voice':
        this.recorder.hear(event)
        break
      case 'held':
        void this.errands.hear(event)
        break
      case 'typing':
        this.#typing(event.thread ?? event.conversation, event.person)
        break
      case 'arrived':
      case 'machine':
        for (const listener of this.#news) listener(event)
        break
    }
  }

  /** They stand where they stood: neither the lists are read again for it, nor does anybody come or go. */
  #know(people: readonly Person[]): void {
    const now = new Map(people.map((p) => [p.name, p]))
    this.#set({ people: this.#state.people.map((p) => now.get(p.name) ?? p) })
  }

  /** The person is here: whoever moves, types or scrolls in this tab, where the chat tells them of messages. */
  #use = (): void => {
    const now = Date.now()
    const { status } = this.#state
    if (now - this.#used < USED_EVERY || !inside(status) || onlyLooks(status)) return
    this.#used = now
    const { timeZone: zone } = Intl.DateTimeFormat().resolvedOptions()
    void this.call('presence::set', { zone }).catch(() => {})
  }

  readPrefs = async (): Promise<void> => {
    const turn = this.#turn
    const chosen = this.#chosen
    const prefs = await this.call<Prefs>('prefs::get')
    if (turn === this.#turn && chosen === this.#chosen) this.#set({ prefs })
  }

  /** Shown at once. What could not be kept goes back to what it was, and whoever changed it says why. */
  async setPrefs(change: Partial<Prefs>): Promise<void> {
    const turn = this.#turn
    const chosen = ++this.#chosen
    const { prefs } = this.#state
    if (prefs) this.#set({ prefs: { ...prefs, ...change } })
    const last = () => turn === this.#turn && chosen === this.#chosen
    try {
      const kept = await this.call<Prefs>('prefs::set', { ...change })
      if (last()) this.#set({ prefs: kept })
    } catch (error) {
      if (last()) {
        this.#set({ prefs })
        // One before this may have been kept meanwhile.
        void this.readPrefs().catch(() => {})
      }
      throw error
    }
  }

  #forget(): void {
    for (const id of this.#outbox.keys()) drop(id)
    this.#outbox.clear()
    this.onForget?.()
    this.#clear()
  }

  /** Nothing of this team is on screen any more, nor comes from what was asked before. */
  #clear(): void {
    this.#turn += 1
    this.#postponed = false
    this.#set({
      conversations: null,
      sections: [],
      activity: 0,
      due: 0,
      people: [],
      prefs: null,
      machines: [],
      waiting: [],
      talks: {},
      threads: {},
      mine: [],
      begun: [],
      scheduled: [],
      out: [],
      kinds: [],
      emoji: [],
      typing: {},
      recovery: null,
    })
  }

  /** The machine left the team: nothing of the chat stays in this browser. */
  onForget: (() => void) | null = null

  /** Conversations, people and machines, once for any number of changes in a row. */
  #conversations = lastWins(() =>
    this.call<Pick<State, 'sections' | 'level' | 'activity' | 'due'> & { conversations: Conversation[] }>(
      'conversation::list',
    ),
  )

  #readLists = oneAtATime(() =>
    this.#show(async () => {
      const [conversations, people, machines, { threads }] = await Promise.all([
        this.#conversations(),
        this.call<{ people: Person[] }>('person::list'),
        this.call<{ machines: Machine[]; waiting: Ask[] }>('machine::list'),
        this.call<{ threads: ThreadItem[] }>('thread::list'),
      ])
      paint(people.people)
      return { ...conversations, ...people, ...machines, mine: threads }
    }),
  )

  /** Only what the person changes of their own list: a star does not make every pane read everything. */
  #readConversations = oneAtATime(() => this.#show(async () => ({ ...(await this.#conversations()) })))

  #readDrafts = oneAtATime(() =>
    this.#beside(async () => {
      const since = readingDrafts()
      const { drafts } = await this.call<{ drafts: DraftItem[] }>('draft::list')
      return () => {
        takeDrafts(drafts, since)
        return { begun: drafts }
      }
    }),
  )

  #readScheduled = oneAtATime(() =>
    this.#beside(async () => {
      const { scheduled } = await this.call<{ scheduled: Scheduled[] }>('schedule::list', { ...this.#clock })
      return () => ({ scheduled })
    }),
  )

  #readEmoji = oneAtATime(() =>
    this.#beside(async () => {
      const { emoji } = await this.call<{ emoji: TeamEmoji[] }>('emoji::list')
      return () => ({ emoji })
    }),
  )

  /** The page asks when it knows of another worker, and when the person looks at what there is. */
  readKinds = oneAtATime(() =>
    this.#beside(async () => {
      if (!this.#state.status?.can.things) return () => ({ kinds: [] })
      const { kinds } = await this.call<{ kinds: ThingKind[] }>('thing::kinds')
      return () => ({ kinds })
    }),
  )

  /** Reads what the chat goes on without: when it fails, what was there stays, and the next event asks again. */
  async #beside(read: () => Promise<() => Partial<State>>): Promise<void> {
    const turn = this.#turn
    try {
      const found = await read()
      if (turn === this.#turn) this.#set(found())
    } catch {
      // As said above.
    }
  }

  /** Shows what was read, unless the team is another by then. */
  async #show(read: () => Promise<Partial<State>>): Promise<void> {
    const turn = this.#turn
    try {
      const found = await read()
      if (turn === this.#turn) this.#list(found)
    } catch (error) {
      if (turn === this.#turn && errorCode(error) !== 'NOT_READY') this.#set({ problem: say(error) })
    }
  }

  #list(found: Partial<State>): void {
    const { conversations: before, out, begun } = this.#state
    const now = found.conversations
    this.#set(before && now ? { ...found, out: takenOut(out, before, now, this.#leaving) } : found)
    // Whether a draft can still be sent changed with it, and nobody says so.
    const here = new Set(now?.map((c) => c.id))
    if (now && begun.some((d) => !!d.gone === here.has(d.conversation))) void this.#readDrafts()
  }

  /** They have seen that they are not in it any more. */
  toldOut(id: string): void {
    const { out } = this.#state
    if (out.some((c) => c.id === id)) this.#set({ out: out.filter((c) => c.id !== id) })
  }

  #take(event: Extract<ChatEvent, { type: 'messages' }>): void {
    const talk = this.#state.talks[event.conversation]
    let talks = this.#state.talks
    if (talk) {
      const next = withEvent(talk, event)
      const newAfter = newFrom(talk.newAfter, talk.messages, next.messages, this.isWatched(event.conversation))
      if (next !== talk || newAfter !== talk.newAfter) talks = { ...talks, [event.conversation]: { ...next, newAfter } }
    }
    let threads = this.#state.threads
    for (const [id, thread] of Object.entries(threads)) {
      const root = event.messages.find((m) => m.id === id) ?? thread.root
      const replies = merge(
        thread.replies,
        event.messages.filter((m) => m.thread === id),
        event.gone,
      )
      if (root !== thread.root || replies !== thread.replies) {
        const newAfter =
          thread.newAfter === null ? null : newFrom(thread.newAfter, thread.replies, replies, this.isWatched(id))
        threads = { ...threads, [id]: { ...thread, root, replies, newAfter } }
      }
    }
    const mine = this.#state.mine.map((t) => {
      const message = event.messages.find((m) => m.id === t.message.id)
      return message ? { ...t, message } : t
    })
    let typing = this.#state.typing
    for (const m of event.messages) {
      const key = m.thread ?? m.conversation
      this.#wrote.set(`${key} ${m.person.name}`, Date.now())
      if (typing[key]?.some((t) => t.person.name === m.person.name)) {
        typing = { ...typing, [key]: typing[key].filter((t) => t.person.name !== m.person.name) }
      }
    }
    this.#set({ talks, threads, typing, mine })
  }

  #typing(key: string, person: PersonRef): void {
    const now = Date.now()
    if (now - (this.#wrote.get(`${key} ${person.name}`) ?? 0) < TYPING_LATE) return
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

  /** From a day on: at the first message since then, or at the last one when nothing came after it. */
  since = async (id: string, at: number): Promise<void> => {
    this.#talk(id, { newAfter: this.conversation(id)?.seen ?? 0 })
    await this.#read(id, { at }, ({ messages }) => {
      const first = messages.find((m) => m.at >= at) ?? messages.at(-1)
      return first ? { id: first.id, n: ++this.#focus } : null
    })
  }

  async #read(
    id: string,
    where: Record<string, unknown>,
    focus: Talk['focus'] | ((page: MessagePage) => Talk['focus']) = null,
  ): Promise<void> {
    const shown = () => this.#state.talks[id]?.messages ?? []
    const before = shown()
    const turn = this.#turn
    try {
      const page = await this.call<MessagePage>('message::list', { conversation: id, limit: PAGE, ...where })
      if (turn !== this.#turn) return
      const toEnd = () =>
        this.#withOutbox(
          withNewer(page.messages, before, shown()),
          (o) => o.conversation === id && (!o.thread || !!o.also),
        )
      this.#talk(id, {
        messages: page.more_after ? page.messages : toEnd(),
        moreBefore: page.more_before,
        moreAfter: page.more_after,
        loading: false,
        error: null,
        focus: typeof focus === 'function' ? focus(page) : focus,
      })
    } catch (error) {
      if (turn === this.#turn) this.#talk(id, { loading: false, error: say(error) })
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
      if (this.#state.talks[id]) this.#talk(id, { loading: false })
      throw error
    }
  }

  openThread = async (id: string): Promise<void> => {
    const known = this.#state.threads[id]
    const turn = this.#turn
    const set = (thread: Thread) => {
      if (turn === this.#turn) this.#set({ threads: { ...this.#state.threads, [id]: thread } })
    }
    if (!known) {
      const root = Object.values(this.#state.talks)
        .flatMap((talk) => talk.messages)
        .find((m) => m.id === id)
      set({ root: root ?? null, replies: [], newAfter: null, loading: true, error: null })
    }
    try {
      const answer = await this.call<{ message: Message | null; replies: Message[]; seen: number }>('thread::get', {
        message: id,
      })
      set({
        root: answer.message,
        replies: this.#withOutbox(
          withNewer(answer.replies, known?.replies ?? [], this.#state.threads[id]?.replies ?? []),
          (o) => o.thread === id,
        ),
        newAfter: this.#state.threads[id]?.newAfter ?? answer.seen,
        loading: false,
        error: null,
      })
    } catch (error) {
      const now = this.#state.threads[id]
      set({
        root: now?.root ?? null,
        replies: now?.replies ?? [],
        newAfter: now?.newAfter ?? null,
        loading: false,
        error: say(error),
      })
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

  readThread(id: string): void {
    const root = this.#state.threads[id]?.root
    if (!root?.replies?.unread) return
    const message = { ...root, replies: { ...root.replies, unread: 0 } }
    this.#take({ type: 'messages', conversation: root.conversation, messages: [message], gone: [] })
    void this.call('thread::read', { message: id }).catch(() => this.#readLists())
  }

  /** To come back to it: everything from this message on is new again. */
  async unreadFrom(m: Message): Promise<void> {
    this.#talk(m.conversation, { newAfter: m.seq - 1 })
    await this.call('conversation::read', { conversation: m.conversation, seq: m.seq - 1 })
  }

  typing(conversation: string, thread?: string): void {
    const key = thread ?? conversation
    const now = Date.now()
    if (now - (this.#typed.get(key) ?? 0) < TYPING_EVERY) return
    this.#typed.set(key, now)
    void this.call('typing', { conversation, ...(thread ? { thread } : {}) }).catch(() => {})
  }

  /**
   * What was written is sent. The others take a sign that comes right after it for one about it, so the next is told
   * once they would not.
   */
  stoppedTyping(key: string): void {
    this.#typed.set(key, Date.now() - TYPING_EVERY + TYPING_LATE + 500)
  }

  /* sending */

  #as(): string {
    const { status } = this.#state
    return `${status?.team?.id} ${status?.me?.name}`
  }

  #withOutbox(messages: readonly Message[], fits: (out: Outbound) => boolean): readonly Message[] {
    const me = this.#state.status?.me
    const here = new Set(messages.map((m) => m.id))
    const waits = [...this.#outbox.values()].filter((o) => o.as === this.#as() && !here.has(o.id) && fits(o))
    return me && waits.length > 0
      ? merge(
          messages,
          waits.map((o) => asMessage(o, me)),
          [],
        )
      : messages
  }

  /** Takes a message in at once, whatever the connection does; it leaves in the order it was written. */
  send(content: {
    conversation: string
    thread: string | null
    also?: boolean
    text: string
    files: FileInfo[]
    ask?: Asking
    things?: readonly Thing[]
    voice?: Spoken
  }): void {
    this.#put({ ...content, id: uuid(), as: this.#as(), at: Date.now() })
    void this.#send()
  }

  /** Chooses in a question, or takes it back. What came of it is on screen when this is done. */
  async answer(m: Message, { option, on, number }: Press): Promise<void> {
    const { message } = await this.call<{ message: Message | null }>('message::answer', {
      message: m.id,
      option,
      on,
      ...(on && number !== undefined ? { number } : {}),
    })
    if (message) this.#take({ type: 'messages', conversation: m.conversation, messages: [message], gone: [] })
  }

  #put(out: Outbound): void {
    this.#outbox.set(out.id, out)
    keep(out)
    const me = this.#state.status?.me
    if (!me) return
    this.#take({ type: 'messages', conversation: out.conversation, messages: [asMessage(out, me)], gone: [] })
  }

  #taken(id: string): void {
    this.#outbox.delete(id)
    drop(id)
  }

  async #send(): Promise<void> {
    if (this.#sending) return
    this.#sending = true
    clearTimeout(this.#again)
    const line = this.#line
    for (;;) {
      const out = [...this.#outbox.values()].find((o) => !o.error && o.as === this.#as())
      if (!out) break
      const { id, conversation, thread, also, text, ask, things, voice } = out
      const files = out.files.map((f) => f.id)
      try {
        const { message } = await this.call<{ message: Message | null }>('message::send', {
          id,
          conversation,
          text,
          files,
          ...(thread ? { thread } : {}),
          ...(also ? { also } : {}),
          ...(ask ? { ask } : {}),
          ...(things?.length ? { things } : {}),
          ...(voice ? { voice } : {}),
        })
        this.#taken(id)
        this.#take({ type: 'messages', conversation, messages: message ? [message] : [], gone: message ? [] : [id] })
        // Another connection took over what waits.
        if (line !== this.#line) return
      } catch (error) {
        if (line !== this.#line) return
        if (later(error)) {
          this.#again = setTimeout(() => void this.#send(), SEND_AGAIN)
          break
        }
        this.#put({ ...out, error: say(error) })
      }
    }
    this.#sending = false
  }

  /** What could not be sent goes once more. */
  async retry(m: Message): Promise<void> {
    const out = this.#outbox.get(m.id)
    if (!out) {
      await this.call('message::retry', { id: m.outbox_id })
      return
    }
    const { error: _, ...again } = out
    this.#put(again)
    void this.#send()
  }

  async discard(m: Message): Promise<void> {
    if (!this.#outbox.has(m.id)) {
      await this.call('message::discard', { id: m.outbox_id })
      return
    }
    this.#taken(m.id)
    this.#take({ type: 'messages', conversation: m.conversation, messages: [], gone: [m.id] })
  }

  /* the recovery code */

  /** A code that was shown and not confirmed is shown again, as long as the worker still has it. */
  async #askCode(): Promise<void> {
    if (!this.#state.status?.code_not_kept || this.#state.recovery || this.#postponed) return
    try {
      const { recovery_code } = await this.call<{ recovery_code: string | null }>('recovery::pending')
      if (recovery_code && !this.#postponed) this.#set({ recovery: recovery_code })
    } catch {
      // The list says that it was not confirmed.
    }
  }

  showRecovery(recovery: string): void {
    this.#postponed = false
    this.#set({ recovery })
  }

  postponeRecovery(): void {
    this.#postponed = true
    this.#set({ recovery: null })
  }

  async keptRecovery(): Promise<void> {
    await this.call('recovery::kept')
    this.#set({ recovery: null })
  }
}

/** What waits for the person, wherever in the chat: a number for the browser's tab. */
export function waitingFor(state: State): number {
  const talks = (state.conversations ?? []).reduce(
    (sum, c) => sum + (c.kind === 'direct' && c.muted ? 0 : c.mentions),
    0,
  )
  return talks + unreadThreads(state.mine)
}

/** The conversations with something new, as the view of them has them. */
export const unreadTalks = (state: State): number =>
  (state.conversations ?? []).filter((c) => c.member && !c.muted && c.unread > 0).length

export const unreadThreads = (mine: readonly ThreadItem[]): number =>
  mine.reduce((sum, t) => sum + (t.muted ? 0 : (t.message.replies?.unread ?? 0)), 0)

/** The part of the chat a component shows; it draws again only when that part changes. */
export function useChat<T>(model: ChatModel, pick: (state: State) => T): T {
  const read = useCallback(() => pick(model.state), [model, pick])
  return useSyncExternalStore(model.subscribe, read)
}
