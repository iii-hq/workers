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
export const largest = (): number => (grows() ? 2 : 1)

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

/** How many lines words may take with letters `times` as large as usual; those past `most` aren't counted. */
export function linesIn(room: number, words: string, size: number, times: number, most = Number.POSITIVE_INFINITY) {
  let [line, x] = [1, 0]
  for (const word of words.trim().split(/( |\n)/)) {
    const w = wordsWidth(word, size) * times
    if (word === '\n' || (x > 0 && word !== ' ' && x + w > room - SPARE)) {
      line++
      x = 0
    }
    if (word !== '\n') x += w
    // One that is wider than its place goes on in the next line. A place not measured yet has no width.
    for (; x > room && line <= most; x -= room) line++
    if (line > most) return line
  }
  return line
}
const inLines = (room: number, words: string, lines: number, size: number): boolean =>
  linesIn(room, words, size, largest(), lines) <= lines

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

// ── Words over buttons ──────────────────────────────────────────────────────

/** How tall something is with letters `times` as large as usual. */
export type Tall = (times: number) => number
/** As tall as they are, so tall and no more, or a share of what is left. */
export interface Place {
  height?: number
  weight?: number
}

/** The app's bar over a page. */
const BAR = 56
/** Of the window: what words that don't scroll may take with the largest letters, and what that leaves the screens. */
const [MOST, SCREENS] = [0.45, 0.2]
/** What is seen of the window while the keyboard is open. */
const TYPING = 0.58

/** Longer than any phone: from there on nobody counts. */
const ENDLESS = 60
/** Words of the usual size, in all the lines they need or in `most` of them. */
export const linesTall =
  (room: number, words: string, most = ENDLESS): Tall =>
  (times) =>
    Math.min(linesIn(room, words, 14, times, most), most) * 20 * times

/**
 * How words stand between the screens above and the buttons under them, on a phone, where nobody knows how large the
 * letters are. While they have room with the largest there can be they just stand there. When only large letters would
 * push the buttons off, they are as tall as with the usual ones, and what is more scrolls. Where even that isn't sure,
 * or they are long, they share what is left with the screens: then the buttons have their room whatever the letters
 * are. A share, too, is no taller than the words with the usual letters: nothing is empty under them.
 *
 * `rest`: all that stands there with them; `cap`: as tall as a list gets; `alone`: in a place of its own, which has
 * nothing to share.
 */
export function placeOf(
  words: Tall,
  rest: Tall,
  { typing = false, cap, alone = false }: { typing?: boolean; cap?: number; alone?: boolean } = {},
): Place {
  const window = iii.env.height || 844
  const left = typing ? window * TYPING : window * (1 - SCREENS)
  const most = Math.min(window * MOST, left - BAR - rest(largest()))
  const upTo = Math.min(most, cap ?? most)
  if (words(largest()) <= upTo) return {}
  const usual = Math.ceil(words(1))
  if (usual <= upTo) return { height: usual }
  if (alone) return { height: Math.floor(upTo) }
  if (cap && cap <= most) return { height: cap }
  const shared = window - BAR - rest(1)
  return { weight: usual * 2 < shared ? Math.ceil((usual / (shared - usual)) * 100) / 100 : 1 }
}
