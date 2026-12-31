/**
 * Drafts on every machine of a person, for both pages. The words go to the worker when the person pauses, or goes
 * elsewhere, and from there to their other machines. What another machine wrote shows only where nothing was written
 * since the last time both were the same: nobody loses what they are writing.
 */

import type { DraftItem } from './api'

/** After the last key. Each time is an entry on the server. */
const PAUSE = 2_000

export interface Where {
  conversation: string
  thread?: string
}

type Save = (draft: Where & { text: string }) => Promise<unknown>

/** The fields of a page. A draft's key is its thread, else its conversation. */
export interface Fields {
  text(key: string): string
  /** Another machine wrote it. */
  put(key: string, text: string): void
  /** The worker has what is in the field now. */
  saved?(key: string): void
}

export class DraftSync {
  #fields: Fields
  #save: Save | null = null
  /** Where a draft belongs: the worker asks for more than the key. */
  #places = new Map<string, Where>()
  /** The words that the worker has, too. What differs from them was written here. */
  #synced = new Map<string, string>()
  #timers = new Map<string, ReturnType<typeof setTimeout>>()
  /** When the words of a draft last went out or came back, in steps of `#step`. */
  #moved = new Map<string, number>()
  #step = 0

  constructor(fields: Fields) {
    this.#fields = fields
  }

  /** Who takes the words to the worker. */
  saves(by: Save): void {
    this.#save = by
  }

  /** Says where a draft belongs, before anything is written in it. */
  place(key: string, conversation: string, thread?: string | null): void {
    this.#places.set(key, { conversation, ...(thread ? { thread } : {}) })
  }

  /** The fields of a conversation and of its threads, as far as something was written in them. */
  keysOf(conversation: string): string[] {
    return [...this.#places].flatMap(([key, where]) => (where.conversation === conversation ? [key] : []))
  }

  synced = (key: string): string => this.#synced.get(key) ?? ''

  /** What the worker had when the page was closed. */
  known(key: string, text: string): void {
    this.#synced.set(key, text)
  }

  /** The person wrote: it goes when they pause. */
  changed(key: string): void {
    clearTimeout(this.#timers.get(key))
    this.#timers.set(
      key,
      setTimeout(() => void this.save(key), PAUSE),
    )
  }

  /** Takes one draft to the worker now. */
  async save(key: string): Promise<void> {
    clearTimeout(this.#timers.get(key))
    this.#timers.delete(key)
    const where = this.#places.get(key)
    if (!this.#save || !where || !this.#isUnsaved(key)) return
    const text = this.#fields.text(key)
    this.#moved.set(key, ++this.#step)
    try {
      await this.#save({ ...where, text })
      this.#synced.set(key, text)
      this.#fields.saved?.(key)
    } catch {
      // It stays in the field, and goes with the next change or the next connection.
    }
    this.#moved.set(key, ++this.#step)
  }

  saveAll(): void {
    for (const key of this.#places.keys()) void this.save(key)
  }

  /** Before the worker is asked for its drafts: what moves from then on is newer than its answer. */
  reading = (): number => this.#step

  /** What the worker has, as of `since`. The field that was written in keeps what is in it. */
  take(items: readonly DraftItem[], since: number): void {
    const there = new Map(items.map((item) => [item.thread ?? item.conversation, item]))
    for (const [key, item] of there) this.place(key, item.conversation, item.thread)
    for (const key of this.#places.keys()) {
      const text = there.get(key)?.text ?? ''
      const now = this.#fields.text(key)
      if ((this.#moved.get(key) ?? 0) > since) continue
      if (now === text) this.#synced.set(key, text)
      else if (!this.#isUnsaved(key) && (text || now.trim())) {
        this.#synced.set(key, text)
        this.#fields.put(key, text)
      }
    }
  }

  /** Another team or person: nothing of the one before goes anywhere. */
  forget(): void {
    for (const timer of this.#timers.values()) clearTimeout(timer)
    for (const map of [this.#timers, this.#places, this.#synced, this.#moved]) map.clear()
  }

  #isUnsaved = (key: string) => this.#fields.text(key) !== this.synced(key)
}
