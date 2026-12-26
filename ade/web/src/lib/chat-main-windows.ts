/** The main windows of this browser, as one chat's own window finds them. */

import type { ChatWindowMessage } from '@/lib/chat-window-messages'
import type { ChatWindowTarget } from '@/lib/chat-window-target'

/** How long they have to answer, and the rest after the first. */
const ANSWER_MS = 600
const CHOICE_MS = 120

/** On each page's window, so that one it opened can tell whose it is. */
interface Marked {
  iiiChatWindowId?: string
}

export function newWindowId(): string {
  return `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`
}

export class MainWindows {
  private answers: { from: string; focusedAt: number }[] = []
  private onAnswer: (() => void) | null = null
  private focusedAt = 0
  private readonly onFocus = () => {
    this.focusedAt = Date.now()
  }

  constructor(
    private readonly id: string,
    private readonly window: Window,
    private readonly send: (message: ChatWindowMessage) => void,
  ) {}

  start(): () => void {
    const marked = this.window as Marked
    marked.iiiChatWindowId = this.id
    this.window.addEventListener('focus', this.onFocus)
    if (this.window.document.hasFocus()) this.onFocus()
    return () => this.window.removeEventListener('focus', this.onFocus)
  }

  /** This is one. */
  answer(to: string): void {
    const { id: from, focusedAt } = this
    this.send({ type: 'main', to, from, focusedAt })
  }

  heard(answer: { from: string; focusedAt: number }): void {
    this.answers.push(answer)
    this.onAnswer?.()
  }

  /** The one used last, or `null` when none answers. */
  find(): Promise<string | null> {
    this.answers = []
    return new Promise((resolve) => {
      const settle = () => {
        this.onAnswer = null
        const [last] = this.answers.sort((a, b) => b.focusedAt - a.focusedAt)
        resolve(last?.from ?? null)
      }
      let timer = this.window.setTimeout(settle, ANSWER_MS)
      this.onAnswer = () => {
        if (this.answers.length > 1) return
        this.window.clearTimeout(timer)
        timer = this.window.setTimeout(settle, CHOICE_MS)
      }
      this.send({ type: 'who-is-main', from: this.id })
    })
  }

  show(main: string, target: ChatWindowTarget): void {
    this.send({ type: 'show', to: main, target })
    // A page may bring the window that opened it to the front; any other can
    // only be asked to come (it calls `focus` itself), and may be refused.
    try {
      const opener = this.window.opener as (Window & Marked) | null
      if (opener?.iiiChatWindowId === main) opener.focus()
    } catch {
      // Somewhere else by now.
    }
  }
}
