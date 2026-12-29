/**
 * Where each chat is, as one browser window sees it, and what it last had to
 * say about that. `ChatWindows` moves them; the page subscribes.
 */

/**
 * Where a chat is, seen from this window:
 * - `here`: nowhere else, so this window may show it
 * - `opening`: its window is on the way, once nothing is being sent any more
 * - `away`: in its own window
 * - `asked`: in its own window, which was asked to give it back
 * - `moving`: its draft is on the way here, or it isn't clear yet where it is
 * - `unread`: back here, but the session's draft could not be read
 */
export type ChatPlace =
  | 'here'
  | 'opening'
  | 'away'
  | 'asked'
  | 'moving'
  | 'unread'

export interface Held {
  place: Exclude<ChatPlace, 'here'>
  /** The window that has it; none while it is only on the way. */
  holder?: string
  /** What the person should know where the chat would be. */
  note?: string
}

export class ChatPlaces {
  protected readonly held = new Map<string, Held>()
  private readonly listeners = new Set<() => void>()
  private readonly timers = new Map<string, number>()
  private noticeText: string | null = null

  constructor(private readonly window: Window) {}

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  place(id: string): ChatPlace {
    return this.held.get(id)?.place ?? 'here'
  }

  note(id: string): string | null {
    return this.held.get(id)?.note ?? null
  }

  /** The last thing that went wrong, for the person. */
  get notice(): string | null {
    return this.noticeText
  }

  readonly clearNotice = (): void => this.say(null)

  protected say(text: string | null): void {
    if (this.noticeText === text) return
    this.noticeText = text
    this.emit()
  }

  protected hold(id: string, held: Held): void {
    this.held.set(id, held)
    this.emit()
  }

  protected release(id: string): void {
    this.stopTimer(id)
    this.held.delete(id)
    this.emit()
  }

  protected startTimer(id: string, ms: number, run: () => void): void {
    this.stopTimer(id)
    this.timers.set(id, this.window.setTimeout(run, ms))
  }

  protected stopTimer(id: string): void {
    const timer = this.timers.get(id)
    if (timer !== undefined) this.window.clearTimeout(timer)
    this.timers.delete(id)
  }

  protected stopTimers(): void {
    for (const id of [...this.timers.keys()]) this.stopTimer(id)
  }

  protected emit(): void {
    for (const listener of this.listeners) listener()
  }
}
