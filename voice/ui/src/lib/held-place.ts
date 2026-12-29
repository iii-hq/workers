/**
 * The place in a chat's draft where a dictation goes: marked as it starts,
 * since the words come a while after and the person goes on meanwhile. The
 * console keeps it (`host.chat.holdPlace`); one without that call gets the
 * text at the end of the draft, as before.
 */

import type { DictationState } from './dictation'
import type { Around } from './fit'
import { deepActiveElement, editableTarget, isChatComposer } from './focus-target'

/** Dictated words in a chat's box, which the console follows until they are changed. */
export interface PlacedWords {
  element(): Element | null
  /** The wording that stands there, also after an undo; null once it was changed, sent or left. */
  text(): string | null
  /** Another wording in its place, in one undo step. */
  replace(text: string): boolean
  release(): void
}

export interface DraftPlace {
  around(): Around
  /** False when the chat is gone: nothing was written. */
  insert(text: string, dictation?: { heard: string; lost?(): void; placed?(words: PlacedWords): void }): boolean
  release(): void
}

export interface PlaceCapableChat {
  holdPlace?(at?: { near?: Element | null }): DraftPlace | null
}

/** The mic that was pressed: its own chat is meant, not the one used last. */
let pressedMic: Element | null = null

export function setPressedMic(mic: EventTarget | null): void {
  pressedMic = typeof Element !== 'undefined' && mic instanceof Element ? mic : null
}

/** After that nobody comes for the place any more. */
const TEXT_MAY_COME_MS = 180_000

interface Dictating {
  lastEndDiscarded?(): boolean
  getState(): Pick<DictationState, 'status'>
  subscribe(listener: () => void): () => void
}

const isOver = ({ status }: Pick<DictationState, 'status'>) => status === 'idle' || status === 'error'

/** Holds the place of the dictation that runs. */
export function followDictation(controller: Dictating, chat: PlaceCapableChat | undefined) {
  let place: DraftPlace | null = null
  let over = isOver(controller.getState())

  const drop = () => {
    place?.release()
    place = null
  }
  const off = controller.subscribe(() => {
    const was = over
    over = isOver(controller.getState())
    if (was === over) return
    if (over) {
      // One sentence that failed says "error" too, and the text of the others
      // is still on its way: the place waits for longer than a stop can take.
      const ended = place
      const wait = controller.lastEndDiscarded?.() ? 0 : TEXT_MAY_COME_MS
      setTimeout(() => {
        if (place === ended) drop()
      }, wait)
      return
    }
    drop()
    const field = editableTarget(deepActiveElement())
    // In the IDE or a search box the text is typed there.
    if (!field || isChatComposer(field)) place = chat?.holdPlace?.({ near: pressedMic }) ?? null
    pressedMic = null
  })

  return {
    /** The place, for the one who puts the text there. */
    take(): DraftPlace | null {
      const taken = place
      place = null
      return taken
    },
    dispose() {
      off()
      drop()
    },
  }
}
