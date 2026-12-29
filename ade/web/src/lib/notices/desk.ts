/**
 * One window's part in showing what the harness sends. Every window of the
 * browser hears every event and keeps the same list; one of them shows the
 * toasts (`BrowserWindows.speaker`), and a sound or a system notice is made by
 * whichever window gets to it first (`oncePerBrowser`).
 */

import type { CompletionBellKind } from '@/lib/completion-bell'
import type { BrowserWindows, WindowMessage } from './browser-windows'
import {
  keepHeld,
  type NoticeRef,
  noticeKey,
  noticeRef,
  RememberedNotices,
  SettledNotices,
  takeHeld,
} from './dismissed'
import type { Notice, NoticeEvent, NoticesHarness, Shows } from './harness'
import type { NoticePermission } from './permission'
import {
  hasDesktopNotifications,
  hasNotificationSound,
  type NoticeSettings,
} from './settings'
import {
  confirmShown,
  isOnScreen,
  type ShownNotice,
  sameList,
} from './shown-notice'
import { SystemNotices } from './system-notice'
import { noticeTitle } from './words'

/** How long the window in front has to say that it shows a notice. */
export const TOOK_MS = 1_000
/** A window that goes may only reload: then it is back in front by then. */
export const HEIR_MS = 2_000
/** Take-backs remembered at most, the oldest go first. */
const MAX_REMEMBERED = 500

/** What the page around it does. */
export interface DeskHost {
  name: (notice: Notice) => string | undefined
  /** Called from the click itself. */
  openChat: (notice: Notice) => void
}

export interface DeskEnv {
  window: Window
  windows: BrowserWindows
  harness: NoticesHarness
  deviceId: string
  host: DeskHost
  settings: () => NoticeSettings
  permission: () => NoticePermission
  /** The browser threw instead of showing one. */
  refused: () => void
  inUse: () => boolean
  /** The person is here, though they clicked outside the page. */
  used: () => void
  /** The person did something about a notice. */
  touched: () => void
  once: (key: string, act: () => Promise<boolean>) => Promise<boolean>
  play: (kind: CompletionBellKind) => Promise<boolean>
}

interface Entry extends ShownNotice {
  /** When it came, in the order of events. */
  at: number
  /** Its toast can be read; the person may still be somewhere else. */
  readable?: boolean
  /** The system has said it, by this window or another one. */
  raised?: boolean
  /** It rang here with no window in front. */
  rang?: boolean
  /** The harness knows that it was shown. */
  told?: boolean
}

const NONE: readonly ShownNotice[] = []

export class NoticeDesk {
  private readonly entries = new Map<string, Entry>()
  private readonly takenBack = new SettledNotices(MAX_REMEMBERED)
  /** Closed by the person, or seen. */
  private readonly dismissed: RememberedNotices
  /** This browser has made its sound. */
  private readonly sounded: RememberedNotices
  private readonly waiting = new Map<string, () => void>()
  private readonly system = new SystemNotices()
  private readonly listeners = new Set<() => void>()
  private events = 0
  private shown: readonly ShownNotice[] = NONE

  constructor(private readonly env: DeskEnv) {
    const { window } = env
    this.dismissed = new RememberedNotices(window, 'iii-notices-dismissed')
    this.sounded = new RememberedNotices(window, 'iii-notices-rang')
  }

  // ── What the page and the presence read ──

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  /** The toasts of this window: the same list until one comes or goes. */
  readonly toasts = (): readonly ShownNotice[] => this.shown

  readonly shows = (): Shows => {
    const { mode, onlyNeedsYou } = this.env.settings()
    return {
      sound: hasNotificationSound(mode),
      system: this.canNotify(),
      only_needs_you: onlyNeedsYou,
    }
  }

  readonly mark = (): number => this.events

  // ── What the harness says ──

  receive({ op, notice, ring, show_on }: NoticeEvent): void {
    this.events += 1
    const { id, revision } = notice
    const had = this.entries.get(id)?.notice
    if (op === 'take-back') {
      this.takenBack.add(notice)
      if (had && had.revision <= revision) this.drop(id)
      return
    }
    if (this.isOver(notice) || (had && revision < had.revision)) return
    if (ring === undefined && show_on === undefined) {
      if (had && had.revision < revision) this.reword(notice)
      return
    }
    const rings = ring === this.env.deviceId
    if ((!rings && show_on !== 'all') || !this.wants(notice)) {
      // A newer one, for another device: the older is no longer true here.
      if (had && had.revision < revision) this.drop(id)
      return
    }
    if (!had || notice.news > had.revision) this.put(notice)
    else {
      if (had.revision < revision) this.reword(notice)
      this.askedAgain(notice)
    }
    void this.show(notice)
    if (rings) void this.ring(notice)
  }

  /**
   * What is open by the harness's word, asked at `mark`: what is not in it any
   * more goes. Only the `first` answer adds something, without a sound: what
   * waits on the person, and what this page had up before a reload. "Done" is
   * open for a day, seen or not; one nobody could be told of rings by itself.
   */
  readonly reconcile = (open: Notice[], mark: number, first: boolean): void => {
    const known = new Map(open.map((notice) => [notice.id, notice]))
    for (const [id, { notice, at }] of [...this.entries]) {
      if (at > mark) continue
      const now = known.get(id)
      if (!now) this.drop(id)
      else if (now.revision <= notice.revision) continue
      // A bundle also gets a new revision when one of its chats was seen.
      else if (now.kind === 'done') this.reword(now, true)
      else if (now.news <= notice.revision) this.reword(now)
      else this.catchUp(now)
    }
    if (!first) return
    const { from, held } = takeHeld(this.env.window)
    for (const notice of open) {
      if (this.isOver(notice) || !this.wants(notice)) continue
      const wasUp = held.has(noticeKey(notice))
      // The windows that stayed know the page that left by the same name.
      const after = wasUp ? from : ''
      // It may have come while this page was loading.
      if (wasUp && this.entry(notice)) void this.notify(notice, after)
      else if (
        !this.entries.has(notice.id) &&
        (wasUp || notice.kind !== 'done')
      )
        this.catchUp(notice, after)
    }
  }

  // ── What the person does ──

  /** Whether its toast can be read in this window, or lies behind another. */
  readonly readable = (notice: Notice, readable: boolean): void => {
    const entry = this.entry(notice)
    if (!entry) return
    entry.readable = readable
    this.tellReadable()
  }

  readonly dismiss = (notice: Notice): void => {
    if (!this.entry(notice)) return
    this.dismissed.add(notice)
    this.env.windows.say({ type: 'dismissed', ...noticeRef(notice) })
    this.drop(notice.id)
    // Unsaid, it would stay up on every other device.
    const { window, harness } = this.env
    if (harness.closed && notice.kind === 'told')
      confirmShown(window, async () => harness.closed?.(notice))
    this.env.touched()
  }

  /** Somebody is here and can read what is up. */
  readonly isWatched = (): boolean => this.env.inUse()

  readonly open = (notice: Notice): void => {
    this.env.used()
    this.dismiss(notice)
    this.env.host.openChat(notice)
  }

  // ── What the windows do ──

  heard(message: WindowMessage): void {
    switch (message.type) {
      case 'raised': {
        const entry = this.entry(message)
        if (entry) entry.raised = true
        return
      }
      case 'took':
        this.waiting.get(noticeKey(message))?.()
        return
      case 'dismissed':
        this.dismissed.note(message)
        if (this.entry(message)) this.drop(message.id)
        return
      case 'gone':
        this.env.window.setTimeout(() => {
          for (const held of message.held) {
            const entry = this.entry(held)
            if (entry) void this.notify(entry.notice, message.from)
          }
        }, HEIR_MS)
    }
  }

  /** Another window is in front, or shows another chat, or a choice changed. */
  readonly refresh = (): void => {
    const { windows, inUse } = this.env
    const looking = windows.front() !== null
    // Back at the console: from here on the toasts have it.
    if (looking) this.system.closeAll()
    else this.hideNames()
    const watched = windows.chatsInFront()
    const seen = windows.front() === windows.id && inUse()
    for (const { notice, raised } of [...this.entries.values()]) {
      if (!this.wants(notice)) this.drop(notice.id)
      // That it is done was said already.
      else if (looking && raised && notice.kind === 'done') this.dismiss(notice)
      else if (seen && isOnScreen(notice, watched)) {
        this.tell(notice)
        // What needs the person is back once they leave it unsettled.
        if (notice.kind !== 'needs-you') this.dismiss(notice)
      }
    }
    // Behind another app the system's notice speaks, not a second one here.
    const up = new Set(this.shown.map(({ key }) => key))
    const here = ({ notice, key }: Entry) =>
      !isOnScreen(notice, watched) &&
      (looking || up.has(key) || notice.quiet || !this.canNotify())
    const toasts = windows.speaks
      ? [...this.entries.values()].filter(here)
      : NONE
    if (!sameList(toasts, this.shown)) {
      this.shown = toasts.map(({ key, notice }) => ({ key, notice }))
      for (const listener of this.listeners) listener()
    }
    this.tellReadable()
    this.tellHeard()
  }

  /** This window goes: what it has up is for the others, or the next page. */
  leave(): void {
    const { window, windows } = this.env
    const toasts = this.shown.map(({ notice }) => notice)
    const held = [...this.system.closeAll(), ...toasts].map(noticeRef)
    // Also with other windows open: they may be reloading as well.
    keepHeld(window, windows.id, held)
    windows.say({ type: 'gone', held })
    // A timer may still be running here.
    this.entries.clear()
    this.refresh()
  }

  // ── Showing ──

  /** News: in front of all others, also of its chat's last one. */
  private put(notice: Notice, key = noticeKey(notice)): void {
    const { id } = notice
    this.system.close(id)
    this.entries.delete(id)
    this.entries.set(id, { key, notice, at: this.events })
    this.refresh()
  }

  /** News from while this browser was away: seen, but not heard. */
  private catchUp(notice: Notice, after = ''): void {
    this.put(notice)
    void this.notify(notice, after)
  }

  /** The same news in other words, in its place: no banner and no sound. */
  private reword(notice: Notice, untold = false): void {
    const { id } = notice
    const entry = this.entries.get(id)
    if (!entry) return
    const told = entry.told && !untold
    this.entries.set(id, { ...entry, notice, at: this.events, told })
    if (this.system.isUp(id)) {
      if (notice.quiet) this.system.close(id)
      else this.raise(notice)
    }
    this.refresh()
  }

  /**
   * The harness has not heard that it was shown. One that lies behind others,
   * unread, comes to the front; one that was seen or heard is only confirmed.
   */
  private askedAgain(notice: Notice): void {
    const { windows } = this.env
    const told = this.entry(notice)?.told
    if (!told && windows.front() !== null)
      this.put(notice, `${noticeKey(notice)}:${this.events}`)
    const entry = this.entry(notice)
    if (!entry || !windows.speaks || !(told || this.sounded.has(notice))) return
    entry.told = false
    this.tell(notice)
  }

  /** Names were turned off with some of them up. */
  private hideNames(): void {
    for (const notice of this.system.named())
      if (!this.env.host.name(notice)) this.raise(notice)
  }

  private async show(notice: Notice): Promise<void> {
    const { windows } = this.env
    if (this.entry(notice)?.raised) return
    const front = windows.front()
    if (front === windows.id) return
    if (front !== null) {
      if (await this.isTaken(notice)) return
      // It may only be slow. One that has crashed doesn't answer at all.
      if (await windows.isAlive(front)) return
    }
    await this.notify(notice)
  }

  /** A system notice, by the first window that can, while none is in front. */
  private async notify(notice: Notice, after = ''): Promise<void> {
    const { windows, once } = this.env
    const wanted = () =>
      !notice.quiet && windows.front() === null && this.canNotify()
    if (!wanted()) return
    await once(
      `system:${noticeKey(notice)}:${after}`,
      async () => wanted() && this.raise(notice),
    )
  }

  private raise(notice: Notice): boolean {
    const { host, window, windows, refused } = this.env
    const entry = this.entry(notice)
    if (!entry) return false
    const body = host.name(notice)
    const up = this.system.show(
      { notice, key: entry.key, body },
      noticeTitle(notice),
      {
        shown: () => this.tell(notice),
        click: () => {
          window.focus()
          // The system said nothing of its words: its toast does now.
          if (notice.kind !== 'told') return this.open(notice)
          this.env.used()
          if (notice.session_id) host.openChat(notice)
        },
      },
    )
    if (up) {
      entry.raised = true
      windows.say({ type: 'raised', ...noticeRef(notice) })
    } else refused()
    return up
  }

  private async ring(notice: Notice): Promise<void> {
    const { windows, once, play, inUse } = this.env
    const wanted = () =>
      !notice.quiet &&
      !this.sounded.has(notice) &&
      this.shows().sound &&
      this.wants(notice) &&
      !this.isOver(notice) &&
      !(inUse() && isOnScreen(notice, windows.chatsInFront()))
    const bad = notice.kind === 'failed' || notice.kind === 'limit'
    const rang = await once(`sound:${noticeKey(notice)}`, async () =>
      wanted() ? play(bad ? 'failed' : 'completed') : false,
    )
    if (!rang) return
    this.sounded.add(notice)
    // No toast over the chat itself: the sound was all of it.
    if (isOnScreen(notice, windows.chatsInFront())) this.tell(notice)
    const entry = this.entry(notice)
    if (entry) entry.rang = windows.front() === null
    this.tellHeard()
  }

  /** Whether the window in front has it, or it is over by itself. */
  private isTaken(notice: Notice): Promise<boolean> {
    const { window } = this.env
    const name = noticeKey(notice)
    return new Promise((resolve) => {
      const done = (taken: boolean) => {
        window.clearTimeout(timer)
        this.waiting.delete(name)
        resolve(taken)
      }
      const timer = window.setTimeout(() => done(false), TOOK_MS)
      this.waiting.set(name, () => done(true))
    })
  }

  // ── Small things ──

  private wants({ kind }: Notice): boolean {
    const { mode, onlyNeedsYou } = this.env.settings()
    return mode !== 'off' && !(onlyNeedsYou && kind === 'done')
  }

  private canNotify(): boolean {
    return (
      hasDesktopNotifications(this.env.settings().mode) &&
      this.env.permission() === 'granted'
    )
  }

  private entry({ id, revision }: NoticeRef): Entry | undefined {
    const entry = this.entries.get(id)
    return entry?.notice.revision === revision ? entry : undefined
  }

  private isOver(notice: Notice): boolean {
    return this.takenBack.has(notice) || this.dismissed.has(notice)
  }

  private drop(id: string): void {
    const entry = this.entries.get(id)
    if (!entry) return
    this.entries.delete(id)
    this.system.close(id)
    this.waiting.get(noticeKey(entry.notice))?.()
    this.refresh()
  }

  private tellReadable(): void {
    const { windows } = this.env
    if (windows.front() !== windows.id) return
    for (const { notice, readable } of this.entries.values())
      if (readable) this.tell(notice)
  }

  /**
   * With no window in front and no way to a system notice the sound was all of
   * it. Unsaid, the next device would ring as well.
   */
  private tellHeard(): void {
    if (this.canNotify()) return
    for (const { notice, rang } of this.entries.values())
      if (rang) this.tell(notice)
  }

  /** The harness waits ten seconds for this, then tries the next way. */
  private tell(notice: Notice): void {
    const entry = this.entry(notice)
    if (!entry || entry.told) return
    entry.told = true
    const { window, windows, harness, deviceId } = this.env
    if (windows.front() === windows.id)
      windows.say({ type: 'took', ...noticeRef(notice) })
    confirmShown(window, () => harness.shown(deviceId, notice))
  }
}
