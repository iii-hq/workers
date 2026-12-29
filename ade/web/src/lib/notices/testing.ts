/**
 * Tests only: a browser with several windows, and a harness that hears them.
 * The windows share storage, channel, locks and permission, as real ones do.
 */

import { vi } from 'vitest'
import {
  __resetCompletionBellForTests,
  type CompletionBellKind,
} from '@/lib/completion-bell'
import {
  HarnessStarting,
  type Notice,
  type NoticeEvent,
  type NoticesHarness,
  type Presence,
} from '@/lib/notices/harness'
import { resetNoticePermissionForTests } from './permission'
import {
  noticeDeviceId,
  resetNoticeSettingsForTests,
  updateNoticeSettings,
} from './settings'
import type { ShownNotice } from './shown-notice'
import { type Notices, startNotices } from './start'

type Connection = Parameters<Parameters<NoticesHarness['onConnection']>[0]>[0]

function memoryStorage() {
  const entries = new Map<string, string>()
  return {
    getItem: (key: string) => entries.get(key) ?? null,
    setItem: (key: string, value: string) => entries.set(key, value),
    removeItem: (key: string) => entries.delete(key),
    clear: () => entries.clear(),
  }
}

const channels = new Set<FakeChannel>()
class FakeChannel {
  onmessage: ((event: { data: unknown }) => void) | null = null
  constructor() {
    channels.add(this)
  }
  postMessage(data: unknown) {
    if (!channels.has(this)) return
    for (const other of channels)
      if (other !== this)
        queueMicrotask(() => other.onmessage?.({ data: structuredClone(data) }))
  }
  close() {
    channels.delete(this)
  }
}

/** One after the other, by name. */
function locks() {
  const last = new Map<string, Promise<unknown>>()
  return {
    request<T>(name: string, act: () => Promise<T>): Promise<T> {
      const before = last.get(name) ?? Promise.resolve()
      const mine = before.then(act, act)
      last.set(
        name,
        mine.catch(() => {}),
      )
      return mine
    },
  }
}

export class FakeNotification extends EventTarget {
  static permission: NotificationPermission = 'granted'
  static requestPermission = vi.fn(async () => FakeNotification.permission)
  /** On the screen now. */
  static up: FakeNotification[] = []
  static made = 0
  static tried = 0
  /** The person saw one come up; taking the place of another is not that. */
  static banners = 0
  /** Some browsers have the name and refuse the thing. */
  static broken = false

  constructor(
    readonly title: string,
    readonly options: NotificationOptions = {},
  ) {
    super()
    FakeNotification.tried += 1
    if (FakeNotification.broken) throw new TypeError('Illegal constructor')
    FakeNotification.made += 1
    const { tag } = options
    const old = FakeNotification.up.find((other) => other.options.tag === tag)
    if (tag && old) old.close()
    else FakeNotification.banners += 1
    FakeNotification.up.push(this)
    queueMicrotask(() => this.dispatchEvent(new Event('show')))
  }
  close() {
    const { up } = FakeNotification
    if (!up.includes(this)) return
    FakeNotification.up = up.filter((other) => other !== this)
    this.dispatchEvent(new Event('close'))
  }
  click() {
    this.dispatchEvent(new Event('click'))
  }
}

export const localStorage = memoryStorage()

/** The harness: what it was told, and what it says is open. */
export const harness = {
  presents: [] as Presence[],
  shown: [] as string[],
  open: [] as Notice[],
  down: false,
  /** So many of the next `present` get no answer. */
  failing: 0,
  /** The next one is heard, and its answer is lost: known after so long. */
  lostAfterMs: 0,
  /** It answers, but has not read its notices yet. */
  starting: false,
}

export class FakeWindow extends EventTarget {
  focused = false
  closed = false
  private leaving = false
  /** Clicked in at least once, so that it can be heard. */
  audible = true
  private stack: string[] = []
  private channel: FakeChannel | undefined
  chats: string[] = []
  covered = false
  names: Record<string, string> = {}
  played: CompletionBellKind[] = []
  opened: Notice[] = []
  sessionStorage = memoryStorage()
  localStorage = localStorage
  document = Object.assign(new EventTarget(), {
    visibilityState: 'visible',
    hasFocus: () => this.focused,
  })
  setTimeout = (run: () => void, ms: number) => setTimeout(run, ms)
  clearTimeout = (timer: number) => clearTimeout(timer)
  notices!: Notices
  hear: (event: NoticeEvent) => void = () => {}
  ready: () => void = () => {}
  connection: (state: Connection) => void = () => {}

  constructor() {
    super()
    windows.add(this)
    this.boot()
  }

  /** The page loads, a first time or again. */
  boot() {
    const server: NoticesHarness = {
      present: async (presence) => {
        if (harness.down || (this.closed && !this.leaving))
          throw new Error('not connected')
        if (harness.failing > 0) {
          harness.failing -= 1
          throw new Error('timed out')
        }
        if (harness.starting) throw new HarnessStarting()
        harness.presents.push(presence)
        if (harness.lostAfterMs > 0) {
          const ms = harness.lostAfterMs
          harness.lostAfterMs = 0
          await new Promise((resolve) => setTimeout(resolve, ms))
          throw new Error('timed out')
        }
        return harness.open
      },
      shown: async (_device, { id, revision }) => {
        if (harness.starting) throw new HarnessStarting()
        harness.shown.push(`${id}:${revision}`)
      },
      onChanged: (listener) => {
        this.hear = listener
        return () => {
          this.hear = () => {}
        }
      },
      onReady: (listener) => {
        this.ready = listener
        return () => {
          this.ready = () => {}
        }
      },
      onConnection: (listener) => {
        this.connection = listener
        listener('connected')
        return () => {
          this.connection = () => {}
        }
      },
    }
    this.notices = startNotices({
      window: this as unknown as Window,
      harness: server,
      host: {
        name: ({ session_id }) => this.names[session_id],
        openChat: (notice) => this.opened.push(notice),
      },
      covered: () => this.covered,
      openChannel: () => {
        this.channel = new FakeChannel()
        return this.channel as unknown as BroadcastChannel
      },
      chats: () => this.chats,
      play: async (kind) => {
        if (this.closed || !this.audible) return false
        this.played.push(kind)
        return true
      },
    })
  }

  focus = vi.fn(() => {
    for (const other of windows) if (other !== this) other.blur()
    this.focused = true
    this.dispatchEvent(new Event('focus'))
  })
  blur() {
    if (!this.focused) return
    this.focused = false
    this.dispatchEvent(new Event('blur'))
  }
  touch() {
    this.dispatchEvent(new Event('pointerdown'))
  }
  show(...chats: string[]) {
    this.chats = chats
    this.notices.look()
  }
  /**
   * What the toasts say, once React has drawn them. They lie on one another,
   * the last one that came in front, and only that one can be read.
   */
  toasts(): Notice[] {
    const { desk } = this.notices
    const up = desk.toasts()
    const keys = up.map(({ key }) => key)
    this.stack = [
      ...this.stack.filter((key) => keys.includes(key)),
      ...keys.filter((key) => !this.stack.includes(key)),
    ]
    for (const { key, notice } of up)
      desk.readable(notice, key === this.stack.at(-1))
    return up.map(({ notice }) => notice)
  }
  /** The one that can be read. */
  front(): Notice | undefined {
    this.toasts()
    const isFront = ({ key }: ShownNotice) => key === this.stack.at(-1)
    return this.notices.desk.toasts().find(isFront)?.notice
  }
  close() {
    this.focused = false
    this.leaving = true
    this.closed = true
    this.dispatchEvent(new Event('pagehide'))
    this.notices.stop()
    windows.delete(this)
  }
  /** Gone without a word. */
  crash() {
    this.closed = true
    this.hear = () => {}
    windows.delete(this)
    this.channel?.close()
  }
  reload() {
    this.dispatchEvent(new Event('pagehide'))
    this.notices.stop()
    this.boot()
  }
}

const windows = new Set<FakeWindow>()

/** The harness has started again: it knows no device, and says so. */
export function harnessIsReady() {
  for (const window of [...windows]) window.ready()
}

/** Every window hears it, by its own connection. */
export function emit(event: NoticeEvent) {
  const { id } = event.notice
  harness.open = harness.open.filter((other) => other.id !== id)
  if (event.op === 'show') harness.open.push(event.notice)
  for (const window of [...windows]) window.hear(event)
}

/** Everybody's sounds, in one list. */
export const sounds = (...all: FakeWindow[]) =>
  all.flatMap(({ played }) => played)

export const systemTitles = () => FakeNotification.up.map(({ title }) => title)

export const wait = (ms: number) => vi.advanceTimersByTimeAsync(ms)

let revision = 0
export function notice(patch: Partial<Notice> = {}): Notice {
  // As the harness does: it rises by any amount.
  revision += 1_735_100_000_000
  return {
    id: 'n-a',
    session_id: 'chat-a',
    kind: 'needs-you',
    revision,
    news: patch.revision ?? revision,
    ...patch,
  }
}

export const show = (
  shown: Notice,
  how: Pick<NoticeEvent, 'ring' | 'show_on'> = { ring: noticeDeviceId() },
) => emit({ op: 'show', notice: shown, ...how })
/** With a revision of its own, as the harness sends it. */
export const takeBack = (gone: Notice) =>
  emit({ op: 'take-back', notice: { ...gone, revision: gone.revision + 1 } })
/** A notice says something else now, and that is no news. */
export const change = (changed: Notice) => emit({ op: 'show', notice: changed })

export function openBrowser() {
  vi.useFakeTimers({ now: new Date(2026, 11, 25, 12) })
  localStorage.clear()
  vi.stubGlobal('localStorage', localStorage)
  vi.stubGlobal(
    'window',
    Object.assign(new EventTarget(), { isSecureContext: true }),
  )
  vi.stubGlobal('navigator', {
    locks: locks(),
    platform: 'MacIntel',
    userAgent: 'test',
  })
  vi.stubGlobal('Notification', FakeNotification)
  FakeNotification.permission = 'granted'
  FakeNotification.up = []
  FakeNotification.made = 0
  FakeNotification.tried = 0
  FakeNotification.banners = 0
  FakeNotification.broken = false
  Object.assign(harness, {
    presents: [],
    shown: [],
    open: [],
    down: false,
    failing: 0,
    lostAfterMs: 0,
    starting: false,
  })
  resetNoticeSettingsForTests()
  resetNoticePermissionForTests()
  __resetCompletionBellForTests()
}

export function closeBrowser() {
  for (const window of [...windows]) window.close()
  channels.clear()
  vi.useRealTimers()
  vi.unstubAllGlobals()
}

/** Its windows have found each other, and the harness has answered. */
export const START_MS = 300

/** A console window the person is in. */
export async function inFront(...chats: string[]) {
  const window = new FakeWindow()
  window.chats = chats
  window.focus()
  window.touch()
  await wait(START_MS)
  return window
}

export async function behind() {
  const window = new FakeWindow()
  await wait(START_MS)
  return window
}

export const both = () =>
  updateNoticeSettings({ mode: 'notifications-and-sound' })
