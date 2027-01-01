/**
 * The windows of one browser as one device: which of them is in front, which
 * chats that one shows, and which window speaks for all (the one in front,
 * else the one that was last). They talk over a BroadcastChannel; without one
 * every window takes itself for the only one.
 */

import type { NoticeRef } from './dismissed'

/** A window that is there answers well within this. */
export const ANSWER_MS = 500

export type WindowMessage =
  | { type: 'who'; from: string }
  | ({ type: 'here'; from: string } & WindowState)
  /** `held`: the notices it had up. */
  | { type: 'gone'; from: string; held: NoticeRef[] }
  /** The harness has heard `said` from this browser; empty: maybe not. */
  | { type: 'beat'; from: string; said: string }
  /** It is the system's notice, by this window. */
  | ({ type: 'raised'; from: string } & NoticeRef)
  /** The window in front shows it. */
  | ({ type: 'took'; from: string } & NoticeRef)
  /** The person closed it, opened its chat, or it was up long enough. */
  | ({ type: 'dismissed'; from: string } & NoticeRef)

interface WindowState {
  front: boolean
  /** When it last came to the front; 0 for never. */
  frontAt: number
  chats: string[]
}

type Outgoing<M = WindowMessage> = M extends WindowMessage
  ? Omit<M, 'from'>
  : never

export interface BrowserWindowsEnv {
  window: Window
  openChannel: () => BroadcastChannel | null
  /** The chats on screen in this window. */
  chats: () => string[]
}

export class BrowserWindows {
  readonly id =
    `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`
  private readonly peers = new Map<string, WindowState>()
  private state: WindowState = { front: false, frontAt: 0, chats: [] }
  private channel: BroadcastChannel | null = null
  private changed: () => void = () => {}
  private readonly asked = new Map<
    string,
    { answer: Promise<boolean>; here: () => void }
  >()

  constructor(private readonly env: BrowserWindowsEnv) {}

  start(
    changed: () => void,
    heard: (message: WindowMessage) => void,
  ): () => void {
    const { window } = this.env
    this.changed = changed
    this.channel = this.env.openChannel()
    if (this.channel)
      this.channel.onmessage = ({ data }: MessageEvent<WindowMessage>) => {
        this.receive(data)
        heard(data)
      }
    const look = () => this.look()
    // A click into a frame of this page also blurs it, before it has focus.
    const lookSoon = () => window.setTimeout(look, 0)
    window.addEventListener('focus', look)
    window.addEventListener('blur', lookSoon)
    window.document.addEventListener('visibilitychange', look)
    this.look()
    this.say({ type: 'who' })
    return () => {
      window.removeEventListener('focus', look)
      window.removeEventListener('blur', lookSoon)
      window.document.removeEventListener('visibilitychange', look)
      this.channel?.close()
      this.channel = null
      this.changed = () => {}
      this.peers.clear()
    }
  }

  /** Read again what this window is, and say so if it changed. */
  look(): void {
    const { document } = this.env.window
    const front = document.visibilityState === 'visible' && document.hasFocus()
    const chats = this.env.chats()
    const was = this.state
    if (front === was.front && chats.join() === was.chats.join()) return
    const came = front && !was.front
    this.state = { front, chats, frontAt: came ? Date.now() : was.frontAt }
    // Only one can be, and the other may not have noticed yet.
    if (came) for (const peer of this.peers.values()) peer.front = false
    this.sayHere()
    this.changed()
  }

  say(message: Outgoing): void {
    this.channel?.postMessage({ ...message, from: this.id })
  }

  /** The window that is in front, if one is. */
  front(): string | null {
    if (this.state.front) return this.id
    for (const [id, { front }] of this.peers) if (front) return id
    return null
  }

  /** The window that speaks for the browser and shows its toasts. */
  speaker(): string {
    const front = this.front()
    if (front) return front
    let best = this.id
    let bestAt = this.state.frontAt
    for (const [id, { frontAt }] of this.peers)
      if (frontAt > bestAt || (frontAt === bestAt && id < best)) {
        best = id
        bestAt = frontAt
      }
    return best
  }

  get speaks(): boolean {
    return this.speaker() === this.id
  }

  get alone(): boolean {
    return this.peers.size === 0
  }

  /** What the window in front shows; nothing when none is. */
  chatsInFront(): string[] {
    const front = this.front()
    if (front === null) return []
    return front === this.id
      ? this.state.chats
      : (this.peers.get(front)?.chats ?? [])
  }

  /** One that doesn't answer has crashed, and is forgotten. */
  isAlive(id: string): Promise<boolean> {
    if (!this.peers.has(id)) return Promise.resolve(false)
    const pending = this.asked.get(id)
    if (pending) return pending.answer
    const { window } = this.env
    let here = () => {}
    const answer = new Promise<boolean>((resolve) => {
      const timer = window.setTimeout(() => {
        this.asked.delete(id)
        this.forget(id)
        resolve(false)
      }, ANSWER_MS)
      here = () => {
        window.clearTimeout(timer)
        this.asked.delete(id)
        resolve(true)
      }
    })
    this.asked.set(id, { answer, here })
    this.say({ type: 'who' })
    return answer
  }

  private forget(id: string): void {
    if (this.peers.delete(id)) this.changed()
  }

  private sayHere(): void {
    this.say({ type: 'here', ...this.state })
  }

  private receive(message: WindowMessage): void {
    switch (message.type) {
      case 'who':
        this.sayHere()
        // It hears of the others by their answer, and they of it by this one.
        if (!this.peers.has(message.from))
          this.peers.set(message.from, { front: false, frontAt: 0, chats: [] })
        return
      case 'here': {
        const { from, front, frontAt, chats } = message
        if (front) for (const peer of this.peers.values()) peer.front = false
        this.peers.set(from, { front, frontAt, chats })
        this.asked.get(from)?.here()
        if (front && this.state.front) this.look()
        this.changed()
        return
      }
      case 'gone':
        this.forget(message.from)
    }
  }
}
