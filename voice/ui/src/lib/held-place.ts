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
  /** The chat it is in; absent on a console that doesn't say. */
  readonly sessionId?: string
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
  getState(): Pick<DictationState, 'status' | 'unwritten'>
  subscribe(listener: () => void): () => void
}

/** A dictation that begins with its end: the kept sound of one that failed. */
export const isWrittenAgain = ({ status }: Pick<DictationState, 'status'>) => status === 'stopping'

const isOver = ({ status }: Pick<DictationState, 'status'>) => status === 'idle' || status === 'error'

/** Nobody types in a field of their own: the words are for a message box. */
const isForChat = () => {
  const field = editableTarget(deepActiveElement())
  return !field || isChatComposer(field)
}

/** Holds the place of the dictation that runs; `forChat` says, as one starts, whether it needs any. */
export function followDictation(controller: Dictating, chat: PlaceCapableChat | undefined, forChat: () => boolean = isForChat) {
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
      const discarded = controller.lastEndDiscarded?.() ?? false
      setTimeout(() => {
        // One that could not be written can be tried again for as long as it is kept.
        if (place === ended && (discarded || !controller.getState().unwritten)) drop()
      }, discarded ? 0 : TEXT_MAY_COME_MS)
      return
    }
    // Written again: nothing is recorded, and the words go where they were meant to.
    if (place && isWrittenAgain(controller.getState())) return
    drop()
    // In the IDE or a search box the text is typed there.
    if (forChat()) place = chat?.holdPlace?.({ near: pressedMic }) ?? null
    pressedMic = null
  })

  return {
    isHeld: () => place !== null,
    /** Whether the words go into the draft of that chat; also true where nobody knows. */
    isIn: (sessionId: string | null | undefined) => !place?.sessionId || place.sessionId === sessionId,
    /** The place, for the one who puts the text there. */
    take(): DraftPlace | null {
      const taken = place
      place = null
      return taken
    },
    /** The place of a dictation that is written again. */
    put(kept: DraftPlace | null) {
      drop()
      place = kept
    },
    dispose() {
      off()
      drop()
    },
  }
}
