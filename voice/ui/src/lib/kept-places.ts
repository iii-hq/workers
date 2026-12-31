/**
 * Where the words of each kept dictation go. One that could not be written can
 * be tried again long after, while another one runs or has gone to another
 * chat: so it takes its field, or its place in a draft, along.
 */

import type { DraftPlace } from './held-place'

export interface Destination {
  /** The field they are typed into; null when they are for a message box. */
  target: HTMLElement | null
  /** The place marked in that box; null where the console marks none. */
  place: DraftPlace | null
}

interface Keeps {
  /** What stands for the newest dictation that is kept; null without one. */
  newestKept(): object | null
  isKept(one: object): boolean
}

export class KeptPlaces {
  private readonly places = new Map<object, Destination>()

  constructor(private readonly controller: Keeps) {}

  /** A dictation ended. When it is kept, `take` gives what was its own. */
  ended(take: () => Destination): void {
    const newest = this.controller.newestKept()
    // One that is here already was kept before this one.
    if (newest && !this.places.has(newest)) this.places.set(newest, take())
  }

  /** The newest one's, for whoever has its words now. */
  take(): Destination | null {
    const newest = this.controller.newestKept()
    const found = (newest && this.places.get(newest)) ?? null
    if (newest) this.places.delete(newest)
    return found
  }

  /** Gives up what belongs to those the person decided about. */
  tidy(): void {
    for (const [one, { place }] of this.places) {
      if (this.controller.isKept(one)) continue
      this.places.delete(one)
      place?.release()
    }
  }

  dispose(): void {
    for (const { place } of this.places.values()) place?.release()
    this.places.clear()
  }
}
