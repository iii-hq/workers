/**
 * Chats in browser windows of their own. A window opened at
 * `#/chat/<session id>` is the whole app around that one chat; every other
 * window of this browser shows, where the chat would be, that it is there.
 *
 * The windows talk over a BroadcastChannel, one per engine, so this holds for
 * one browser and not across devices. A chat's window says `start` when it
 * boots, `here` when somebody asks, and `gone` when it goes. The draft doesn't
 * travel with the chat: every window saves what is written in it and tells
 * the others (`hooks/lib/draft-sync.ts`). So a chat may go once everything is
 * saved, and is here again once its session is read.
 *
 * One instance per page, made by the app and handed down by
 * `ChatWindowsProvider`; the constructor takes what a test needs to fake.
 */

import { type DraftSync, isDraftNews } from '@/hooks/lib/draft-sync'
import { hashForChatWindow } from '@/hooks/use-hash-route'
import { MainWindows, newWindowId } from '@/lib/chat-main-windows'
import { ChatPlaces, type Held } from '@/lib/chat-places'
import {
  chatWindowAddress,
  openNamedWindow,
  showsChat,
} from '@/lib/chat-window-browser'
import { hintChatWindow, hintedChatWindows } from '@/lib/chat-window-hint'
import { chatWindowName } from '@/lib/chat-window-identity'
import type { ChatWindowMessage } from '@/lib/chat-window-messages'
import { type ChatWindowTarget, parseTarget } from '@/lib/chat-window-target'
import {
  ANSWER_MS,
  ASK_AGAIN_MS,
  HINT_MS,
  OPENING_CHECK_MS,
  OPENING_MS,
} from '@/lib/chat-window-times'
import { errText } from '@/lib/errors'

export const CHAT_WINDOW_BLOCKED =
  'Your browser blocked the window. Allow pop-ups for this page and try again.'

/** What the page around it does for it, bound once the stores are up. */
export interface ChatWindowsHost extends DraftSync {
  /** Show `target` in this window, which is a main one or has no main one. */
  show: (target: ChatWindowTarget) => void
  /** A page beside the chat holds work that closing would lose. */
  hasUnsavedWork: () => boolean
  /**
   * Resolves once every message and draft here (or only `chat`'s) is with its
   * session; rejects with why not.
   */
  nothingUnderWay: (chat?: string) => Promise<void>
}

export interface ChatWindowsEnv {
  /** The chat this window is for; `null` in a main window. */
  own: string | null
  /** `null` where the browser has no BroadcastChannel. */
  openChannel: () => BroadcastChannel | null
  /** Turn into the window at `hash`, once nothing gets lost by it. */
  become: (hash: string, next?: ChatWindowTarget) => void
  window: Window
}

const UNSAVED_WORK = 'Save or discard the changes beside it first.'

export class ChatWindows extends ChatPlaces {
  readonly own: string | null
  private readonly id = newWindowId()
  private readonly env: ChatWindowsEnv
  private readonly mains: MainWindows
  private channel: BroadcastChannel | null = null
  private host: ChatWindowsHost | null = null
  private hasLeft = false
  private leaving = false
  /** The chats a click wants here: only their composer may take the caret. */
  private readonly called = new Set<string>()
  /** Another window stopped waiting for this one, and may be gone by now. */
  private taken = false

  constructor(env: ChatWindowsEnv) {
    super(env.window)
    this.env = env
    this.own = env.own
    this.mains = new MainWindows(this.id, env.window, (m) => this.send(m))
    // Before the first drawing: no composer for a chat that is elsewhere.
    for (const id of hintedChatWindows(env.window))
      if (id !== env.own) this.held.set(id, { place: 'moving' })
  }

  // ── What the page reads ──

  /** This chat's window has let its chat go and only waits to be closed. */
  get left(): boolean {
    return this.hasLeft
  }

  /** `id` is here because somebody asked for it, not by itself. */
  wasCalled(id: string): boolean {
    return this.called.has(id)
  }

  /** This window is the one for `id`, and shows it or is about to. */
  private has(id: string): boolean {
    return id === this.own && !this.hasLeft && !this.held.get(id)?.holder
  }

  // ── Coming and going ──

  /** Join the other windows; the returned function leaves without a word. */
  start(host: ChatWindowsHost): () => void {
    const { window } = this.env
    this.host = host
    const channel = this.env.openChannel()
    this.channel = channel
    if (channel)
      channel.onmessage = (event: MessageEvent<ChatWindowMessage>) =>
        this.receive(event.data)
    const stopDrafts = host.connectDrafts(
      (news) => this.send({ type: 'draft', news }),
      (id) => {
        if (this.place(id) === 'unread') this.release(id)
      },
    )
    const stopMains = this.mains.start()
    const onHide = () => this.sayGone()
    // Back from the browser's page cache: what it holds may be out of date.
    const onShow = (event: PageTransitionEvent) => {
      if (event.persisted) window.location.reload()
    }
    window.addEventListener('pagehide', onHide)
    window.addEventListener('pageshow', onShow)
    if (this.own !== null) this.sayStart(this.own)
    for (const [id, { place, holder }] of this.held) {
      if (place !== 'moving' || holder) continue
      this.startTimer(id, channel ? HINT_MS : 0, () => {
        hintChatWindow(window, id, false)
        this.release(id)
      })
    }
    this.send({ type: 'who' })
    return () => {
      stopMains()
      stopDrafts()
      window.removeEventListener('pagehide', onHide)
      window.removeEventListener('pageshow', onShow)
      this.stopTimers()
      channel?.close()
      this.channel = null
      this.host = null
    }
  }

  /**
   * Open `id` in its own window, or bring that window to the front, at the
   * message `entryId`. Called from the click itself: later the browser would
   * block the window.
   */
  open(id: string, entryId?: string): void {
    const { window } = this.env
    if (this.place(id) === 'opening' || !this.host) return
    const popup = openNamedWindow(window, chatWindowName(id))
    if (!popup) {
      this.say(CHAT_WINDOW_BLOCKED)
      return
    }
    if (showsChat(popup, id)) {
      // Its page follows its address, as for a link that is opened there.
      if (entryId) popup.location.hash = hashForChatWindow(id, entryId)
      popup.focus()
      return
    }
    this.say(null)
    const before = this.held.get(id)
    const opening: Held = { place: 'opening' }
    this.hold(id, opening)
    void this.settled(id)
      .then(() => {
        // Opened by its address meanwhile: there it is.
        if (this.held.get(id) !== opening) {
          popup.close()
          return
        }
        popup.location.replace(chatWindowAddress(window, id, entryId))
        this.awaitWindow(id, popup)
      })
      .catch((error: unknown) => {
        popup.close()
        if (this.held.get(id) !== opening) return
        this.called.add(id)
        this.stays(id, before)
        this.say(`The chat stays here: ${errText(error)}`)
      })
  }

  /** Ask the chat's window to give it back; without an answer it is gone. */
  bringBack(id: string): void {
    const held = this.held.get(id)
    if (held?.place !== 'away') return
    this.called.add(id)
    this.hold(id, { ...held, place: 'asked' })
    this.askBack(id)
  }

  private askBack(id: string): void {
    this.send({ type: 'give-back', id })
    this.startTimer(id, ANSWER_MS, () => {
      this.send({ type: 'taken', id })
      this.take(id)
    })
  }

  /** Read the draft of a chat that is `unread` once more. */
  tryAgain(id: string): void {
    if (this.place(id) !== 'unread') return
    this.called.add(id)
    this.take(id)
  }

  /** In a chat's window: back to the main window, with this chat in front. */
  async returnToMain(): Promise<void> {
    const { own } = this
    if (own === null) return
    const target: ChatWindowTarget = { kind: 'chat', id: own }
    const main = await this.mains.find()
    if (main === null) return this.env.become('#/', target)
    await this.leave(() => this.mains.show(main, target))
  }

  /**
   * In a chat's window, what belongs in the main one: another chat, a new
   * one, a page. With no main window open it opens in this one.
   */
  async goTo(target: ChatWindowTarget): Promise<void> {
    if (target.kind === 'chat' && this.place(target.id) === 'away') {
      this.open(target.id, target.entryId)
      return
    }
    const main = await this.mains.find()
    if (main !== null) {
      this.mains.show(main, target)
      return
    }
    // A page fits beside the chat; a chat takes the whole window.
    if (target.kind === 'screen') {
      this.host?.show(target)
      return
    }
    if (target.kind === 'chat')
      this.env.become(hashForChatWindow(target.id, target.entryId))
    else this.env.become('#/', target)
  }

  /** Close this window. One the browser won't close says that it is done. */
  readonly closeWindow = (): void => {
    if (this.host?.hasUnsavedWork()) {
      this.say(UNSAVED_WORK)
      return
    }
    this.sayGone()
    this.hasLeft = true
    // The chat is no longer this window's to write in.
    if (this.own !== null) this.hold(this.own, { place: 'moving' })
    // Nobody finds this window as the chat's any more.
    this.env.window.name = ''
    this.env.window.close()
  }

  // ── What the others say ──

  private receive(message: ChatWindowMessage): void {
    const { own } = this
    switch (message?.type) {
      case 'draft':
        if (isDraftNews(message.news)) this.host?.heardDraft(message.news)
        return
      case 'who':
        if (own !== null && this.has(own)) {
          hintChatWindow(this.env.window, own, true)
          this.send({ type: 'here', id: own, from: this.id })
        }
        return
      case 'start':
        // The same chat in two windows: the newer one keeps it.
        if (!this.has(message.id)) this.sawWindow(message.id, message.from)
        else if (message.from > this.id) void this.leave()
        return
      case 'here':
        // Only a window that starts takes a chat from another: an older one
        // may still say `here` on its way out.
        if (!this.has(message.id) && !this.held.get(message.id)?.holder)
          this.sawWindow(message.id, message.from)
        return
      case 'gone':
        // The other one of two, and this one stays.
        if (this.has(message.id))
          hintChatWindow(this.env.window, message.id, true)
        else if (this.held.get(message.id)?.holder === message.from) {
          if (message.id === own) this.sayStart(own)
          this.take(message.id)
        }
        return
      case 'give-back':
        if (!this.has(message.id)) return
        this.send({ type: 'giving-back', id: message.id })
        void this.leave()
        return
      case 'giving-back':
        if (this.place(message.id) === 'asked')
          this.startTimer(message.id, ASK_AGAIN_MS, () =>
            this.askBack(message.id),
          )
        return
      case 'taken':
        if (this.has(message.id)) {
          this.taken = true
          void this.leave()
        } else if (this.held.has(message.id)) this.take(message.id)
        return
      case 'kept':
        this.heardKept(message)
        return
      case 'who-is-main':
        if (own === null) this.mains.answer(message.from)
        return
      case 'main':
        if (message.to === this.id) this.mains.heard(message)
        return
      case 'show': {
        const target = message.to === this.id && parseTarget(message.target)
        if (!target) return
        if (target.kind === 'chat') this.called.add(target.id)
        this.host?.show(target)
        this.env.window.focus()
      }
    }
  }

  /** `id` is in the window `holder`. What is not saved here still is, or told. */
  private sawWindow(id: string, holder: string, note?: string): void {
    this.stopTimer(id)
    this.called.delete(id)
    this.hold(id, { place: 'away', holder, note })
    void this.settled(id).catch(() => {})
  }

  /** Everything of `id` is with its session, once its composer is gone. */
  private async settled(id?: string): Promise<void> {
    // The composer that just went leaves its last words in the draft first.
    await new Promise((resolve) => setTimeout(resolve, 0))
    await this.host?.nothingUnderWay(id)
  }

  /**
   * Save everything and close, after `last`. A window that can't stays, and
   * says so once.
   */
  private async leave(last?: () => void): Promise<void> {
    const { own, host } = this
    if (own === null || !host || this.leaving) return
    this.leaving = true
    const before = this.held.get(own)
    const moving: Held = { place: 'moving' }
    this.hold(own, moving)
    try {
      if (host.hasUnsavedWork()) throw new Error(UNSAVED_WORK)
      await this.settled()
      if (host.hasUnsavedWork()) throw new Error(UNSAVED_WORK)
      const alone = this.taken && (await this.mains.find()) === null
      this.leaving = false
      this.taken = false
      if (alone) {
        this.stays(own, before)
        this.sayStart(own)
        return
      }
      last?.()
      this.closeWindow()
    } catch (error) {
      this.leaving = false
      this.taken = false
      // An older window that can't go either has it by now.
      if (this.held.get(own) !== moving) return
      this.stays(own, before)
      const reason = errText(error)
      this.say(`The chat stays here: ${reason}`)
      this.send({ type: 'kept', id: own, from: this.id, reason })
    }
  }

  /** It doesn't move after all. One whose session was not read yet still isn't. */
  private stays(id: string, before: Held | undefined): void {
    if (!before) this.release(id)
    else if (before.holder) this.hold(id, before)
    else this.take(id)
  }

  /** `from` can't let the chat go. Of two that can't, the older one keeps it. */
  private heardKept({
    id,
    from,
    reason,
  }: Extract<ChatWindowMessage, { type: 'kept' }>): void {
    if (this.has(id)) {
      if (from < this.id) void this.cede(id, from, reason)
      return
    }
    const { place, holder = from } = this.held.get(id) ?? {}
    // Asked for it, or shows it already.
    if (place === undefined || place === 'asked')
      this.say(`The chat stays in its window: ${reason}`)
    this.sawWindow(id, from < holder ? from : holder)
  }

  /** The chat stays in an older window: this one closes, or says why not. */
  private async cede(own: string, to: string, reason: string): Promise<void> {
    const stays = `It stays in its other window: ${reason}`
    this.sawWindow(own, to, stays)
    try {
      if (this.host?.hasUnsavedWork()) throw new Error(UNSAVED_WORK)
      await this.settled()
      // Unless the other one went after all.
      if (!this.has(own)) this.closeWindow()
    } catch (error) {
      if (!this.has(own))
        this.hold(own, {
          place: 'away',
          holder: to,
          note: `${stays} This window is still open: ${errText(error)}`,
        })
    }
  }

  /** Show `id` here again, once its session's draft is read. */
  private take(id: string): void {
    this.stopTimer(id)
    const moving: Held = { place: 'moving' }
    this.hold(id, moving)
    const read = this.host?.readDraft(id) ?? Promise.resolve()
    void read
      .then(
        () => true,
        () => false,
      )
      .then((done) => {
        // Unless a window took it again meanwhile.
        if (this.held.get(id) !== moving) return
        if (done) {
          this.release(id)
          return
        }
        this.called.delete(id)
        this.hold(id, { place: 'unread' })
      })
  }

  /** The window opened here: until it says so itself, watch for its end. */
  private awaitWindow(id: string, popup: Window): void {
    const until = Date.now() + OPENING_MS
    const check = () => {
      if (this.place(id) !== 'opening') return
      const late = Date.now() > until
      if (!popup.closed && !late) {
        this.startTimer(id, OPENING_CHECK_MS, check)
        return
      }
      if (late) {
        popup.close()
        this.say('The window did not open the chat, so it is back here.')
      }
      this.take(id)
    }
    this.startTimer(id, OPENING_CHECK_MS, check)
  }

  // ── Small things ──

  private send(message: ChatWindowMessage): void {
    this.channel?.postMessage(message)
  }

  private sayStart(own: string): void {
    hintChatWindow(this.env.window, own, true)
    this.send({ type: 'start', id: own, from: this.id })
  }

  /** Once: the window is going, and tells what it may not have saved. */
  private sayGone(): void {
    if (this.hasLeft) return
    this.host?.leaveDrafts()
    const { own } = this
    if (own === null || !this.has(own)) return
    hintChatWindow(this.env.window, own, false)
    this.send({ type: 'gone', id: own, from: this.id })
  }
}
