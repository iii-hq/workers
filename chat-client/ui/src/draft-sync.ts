/**
 * Drafts on every machine of a person, for both pages. The words go to the worker when the person pauses, or goes
 * elsewhere, and from there to their other machines. What another machine wrote shows only where nothing was written
 * since the last time both were the same, nor in the last minute: nobody loses what they are writing. The worker has one
 * draft for each place; where two machines wrote different words, each keeps its own on the screen.
 */

import type { DraftItem } from './api'

/** After the last key. Each time is an entry on the server. */
const PAUSE = 2_000
/** Who wrote here this long ago is still at it: a pause to read is no end. */
const AT_IT = 60_000

export interface Where {
  conversation: string
  thread?: string
}

/** `was`, with an empty text: the draft as it is known here. The worker leaves other words where they are, and says them. */
type Save = (draft: Where & { text: string; was?: string }) => Promise<{ text: string }>

/** The fields of a page. A draft's key is its thread, else its conversation. */
export interface Fields {
  text(key: string): string
  /** Another machine wrote it. */
  put(key: string, text: string): void
  /** What the worker has of it is known now: see `synced` and `isApart`. */
  saved?(key: string): void
}

export class DraftSync {
  #fields: Fields
  #save: Save | null = null
  /** Where a draft belongs: the worker asks for more than the key. */
  #places = new Map<string, Where>()
  /** The words that the worker has, too. What differs from them was written here. */
  #synced = new Map<string, string>()
  /** Where another machine's words are in the worker, and others are in the field here. */
  #apart = new Set<string>()
  /** When the person last wrote in a field of this page. */
  #wrote = new Map<string, number>()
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

  isApart = (key: string): boolean => this.#apart.has(key)

  /** What the worker had when the page was closed. */
  known(key: string, text: string, apart = false): void {
    this.#synced.set(key, text)
    if (apart) this.#apart.add(key)
    else this.#apart.delete(key)
  }

  /** The person wrote: it goes when they pause. */
  changed(key: string): void {
    this.#wrote.set(key, Date.now())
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
    // These words were sent, or thrown away. The ones that the worker has are others, and stay.
    if (this.#apart.has(key) && !text.trim()) {
      this.#apart.delete(key)
      this.#synced.set(key, text)
      this.#fields.saved?.(key)
      return
    }
    this.#moved.set(key, ++this.#step)
    try {
      const isGone = !text.trim()
      const there = await this.#save({ ...where, text, ...(isGone ? { was: this.synced(key) } : {}) })
      // Another machine wrote there since: those words are not the ones that went from here.
      if (isGone && there.text) this.known(key, there.text, true)
      else this.known(key, text)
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
      if ((this.#moved.get(key) ?? 0) > since) continue
      const text = there.get(key)?.text ?? ''
      const now = this.#fields.text(key)
      // Nothing new there: what is here is only not saved yet.
      if (now !== text && (text === this.synced(key) || !(text || now.trim()))) continue
      const gives = now !== text && this.#gives(key, now, text)
      this.#synced.set(key, text)
      if (now === text || gives) this.#apart.delete(key)
      else this.#apart.add(key)
      if (gives) this.#fields.put(key, text)
      else this.#fields.saved?.(key)
    }
  }

  /** Whether the field gives way to what another machine wrote. */
  #gives(key: string, now: string, text: string): boolean {
    // They went on writing there with what was here.
    if (now.trim() && text.startsWith(now)) return true
    if (this.#isUnsaved(key)) return false
    // The same words were sent from there, or there is nothing here to lose.
    if (!text || !now.trim()) return true
    return Date.now() - (this.#wrote.get(key) ?? 0) >= AT_IT
  }

  /** Another team or person: nothing of the one before goes anywhere. */
  forget(): void {
    for (const timer of this.#timers.values()) clearTimeout(timer)
    for (const map of [this.#timers, this.#places, this.#synced, this.#moved, this.#wrote, this.#apart]) map.clear()
  }

  #isUnsaved = (key: string) => this.#fields.text(key) !== this.synced(key)
}
