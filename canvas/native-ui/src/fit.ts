/**
 * What has room where. The person's letters may be twice the usual size, and no screen is told how large they are: what
 * a button says must fit with the largest there can be. So each place says how wide it is, and a button has the first of
 * its words that go in there (`test/letters.ts` measures all of them again).
 */

import { iii } from '@iii-dev/native-ui'
import { askOf } from './model/ask'
import { type ButtonLook, buttonWidth, wordsWidth } from './model/letters'
import { isRoomy, isTight } from './ui'

/** The desktop has no setting for the size of the letters. */
export const grows = (): boolean => iii.env.platform !== 'macos' && iii.env.platform !== 'web'
const largest = (): number => (grows() ? 2 : 1)

/** The table of widths is measured, and no phone draws exactly by it. */
const SPARE = 4

/** The first of `all` that has room, else the last one. What turns while one waits for the answer takes an icon's place. */
export const say = (room: number, all: readonly string[], look?: ButtonLook): string =>
  all.find((words) => buttonWidth(words, largest(), look) <= room - SPARE) ?? all[all.length - 1]

/** What a button takes at the most. */
export const takes = (words: string, look?: ButtonLook): number => buttonWidth(words, largest(), look)

/** Whether a small word stays in one piece there. */
export const holds = (room: number, word: string): boolean => wordsWidth(word, 12) * largest() <= room

/** The first of these sizes at which no word is broken in two, else the last one. */
export const unbroken = (room: number, words: string, sizes: readonly number[]): number =>
  sizes.find((size) => words.split(' ').every((word) => wordsWidth(word, size) * largest() <= room)) ??
  sizes[sizes.length - 1]

/** Whether words may need no more than so many lines there. */
function inLines(room: number, words: string, lines: number, size: number): boolean {
  const wide = (some: string) => wordsWidth(some, size) * largest()
  let [line, x] = [1, 0]
  for (const word of words.trim().split(/( |\n)/)) {
    const w = wide(word)
    if (word === '\n' || (x > 0 && word !== ' ' && x + w > room - SPARE)) {
      line++
      x = 0
    }
    if (word !== '\n') x += w
    // One that is wider than its place goes on in the next line. A place not measured yet has no width.
    for (; x > room && line <= lines; x -= room) line++
    if (line > lines) return false
  }
  return true
}

/** What an agent asks, where it has `lines` lines of letters of this size: the part that asks, unless all of it has room. */
export const askIn = (question: string, room: number, lines: number, size = 14): string =>
  askOf(question, (words) => inLines(room, words, lines, size))

/** Beside a canvas on a fold an icon would take the room of the words. */
export const roomyIcon = (icon: string): string | undefined => (isTight() && grows() ? undefined : icon)

/** What stands beside a canvas. A tablet's is a little wider than a computer's: its largest letters need that. */
export const sideWidth = (): number => (!isRoomy() ? 264 : grows() ? 356 : 340)
/** The margin at both ends of it, and of what is under a canvas on a phone. */
const [SIDE_PAD, PHONE_PAD] = [20, 16]
export const sideRoom = (): number => sideWidth() - 2 * SIDE_PAD
export const phoneRoom = (): number => (iii.env.width || 390) - 2 * PHONE_PAD
