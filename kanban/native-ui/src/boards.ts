/**
 * Which board is on screen: this machine's own, or its team's. What is kept
 * on this device about a board is kept for each of them.
 */

import { createSignal } from '@iii-dev/native-ui'
import { setBoard, type Which } from './api'

const [which, setWhich] = createSignal<Which>('local')

export { which }

/** The board on screen, and the one the calls are about from here on. */
export function lookAt(next: Which): void {
  setWhich(next)
  setBoard(next)
}

/** The storage key of what each board keeps by itself. */
export const kept = (name: string): string => (which() === 'team' ? `${name}:team` : name)
