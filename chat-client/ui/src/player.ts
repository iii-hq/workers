/** Plays voice messages, one at a time: the next one begins where the last one stops. */

import { useCallback, useSyncExternalStore } from 'react'
import { say } from './say'

export interface Playing {
  state: 'loads' | 'plays' | 'rests'
  /** In seconds. */
  at: number
  error: string | null
}

/** What it needs of an `Audio`. */
export type Sound = Pick<HTMLAudioElement, 'src' | 'currentTime' | 'duration' | 'play' | 'pause'> & {
  onended: (() => void) | null
}

/** It can not start by itself later: the browser wants a press for it. */
const refused = (error: unknown) => (error as Error | null)?.name === 'NotAllowedError'
const stopped = (error: unknown) => (error as Error | null)?.name === 'AbortError'

export class Player {
  #sound: Sound | null = null
  #id: string | null = null
  #now: Playing | null = null
  #link: string | null = null
  #frame: ReturnType<typeof setInterval> | undefined
  #listeners = new Set<() => void>()
  /** How often each message is on screen: in its conversation, and in its thread beside it. */
  #drawn = new Map<string, number>()

  constructor(private readonly make: () => Sound = () => new Audio() as Sound) {}

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener)
    return () => void this.#listeners.delete(listener)
  }
  of = (id: string): Playing | null => (this.#id === id ? this.#now : null)

  #tell(change: Partial<Playing>): void {
    if (!this.#now) return
    this.#now = { ...this.#now, ...change }
    for (const listener of this.#listeners) listener()
  }

  /** Plays it, or lets it rest. */
  toggle(id: string, load: () => Promise<Blob>): void {
    const now = this.of(id)
    if (now?.state === 'plays') {
      this.#sound?.pause()
      this.#rest()
    } else if (now?.state !== 'loads') void this.#play(id, load, now?.at ?? 0)
  }

  /** Goes on from there. */
  seek(id: string, at: number, load: () => Promise<Blob>): void {
    const now = this.of(id)
    if (now && this.#sound && this.#link) {
      this.#sound.currentTime = at
      this.#tell({ at })
    } else if (now) this.#tell({ at })
    else void this.#play(id, load, at)
  }

  /** The message is on screen, until what this gives is called. It goes on for as long as it is anywhere. */
  drawn(id: string): () => void {
    this.#drawn.set(id, (this.#drawn.get(id) ?? 0) + 1)
    return () => {
      const left = (this.#drawn.get(id) ?? 1) - 1
      if (left > 0) return void this.#drawn.set(id, left)
      this.#drawn.delete(id)
      if (this.#id === id) this.#stop()
    }
  }

  async #play(id: string, load: () => Promise<Blob>, at: number): Promise<void> {
    if (this.#id !== id) this.#stop()
    // One for all of them: a phone lets the page play only what a press began.
    this.#sound ??= this.make()
    const sound = this.#sound
    this.#id = id
    this.#now = { state: this.#link ? 'plays' : 'loads', at, error: null }
    this.#tell({})
    try {
      if (!this.#link) {
        const blob = await load()
        if (this.#id !== id) return
        this.#link = URL.createObjectURL(blob)
        sound.src = this.#link
        sound.currentTime = this.#now?.at ?? at
      }
      sound.onended = () => {
        this.#rest()
        this.#tell({ at: 0 })
        sound.currentTime = 0
      }
      await sound.play()
      if (this.#id !== id) return
      this.#tell({ state: 'plays' })
      clearInterval(this.#frame)
      this.#frame = setInterval(() => this.#tell({ at: sound.currentTime }), 50)
    } catch (error) {
      if (this.#id !== id || stopped(error)) return
      this.#rest()
      this.#tell({ error: refused(error) ? 'It is here now. Press again to hear it.' : say(error) })
    }
  }

  #rest(): void {
    clearInterval(this.#frame)
    this.#tell({ state: 'rests' })
  }

  #stop(): void {
    this.#sound?.pause()
    clearInterval(this.#frame)
    if (this.#link) URL.revokeObjectURL(this.#link)
    this.#link = null
    this.#id = null
    this.#now = null
    for (const listener of this.#listeners) listener()
  }
}

export const player = new Player()

export const usePlaying = (id: string) =>
  useSyncExternalStore(
    player.subscribe,
    useCallback(() => player.of(id), [id]),
  )
