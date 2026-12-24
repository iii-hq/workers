/**
 * What has room where. The person's letters may be twice the usual size, and no screen is told how large they are: what
 * a button says must fit with the largest there can be. So each place says how wide it is, and a button has the first of
 * its words that go in there (`test/letters.ts` measures all of them again).
 */

import { iii } from '@iii-dev/native-ui'
import { askOf } from './model/ask'
import { type ButtonLook, buttonWidth, wordsWidth } from './model/letters'
import { isPutAway } from './store'
import { isRoomy, isTight, isWide } from './ui'

/** The desktop has no setting for the size of the letters. */
export const grows = (): boolean => iii.env.platform !== 'macos' && iii.env.platform !== 'web'
export const largest = (): number => (grows() ? 2 : 1)
/** The same where it is known: an iPhone's and an iPad's app has them as large as usual, whatever the person set. */
export const letters = (): number => (iii.env.platform === 'ios' || iii.env.platform === 'ipados' ? 1 : largest())

/** The table of widths is measured, and no phone draws exactly by it. */
const SPARE = 4

/** The first of `all` that has room, else the last one. What turns while one waits for the answer takes an icon's place. */
export const say = (room: number, all: readonly string[], look?: ButtonLook): string =>
  all.find((words) => buttonWidth(words, largest(), look) <= room - SPARE) ?? all[all.length - 1]

/** What a button takes at the most. */
export const takes = (words: string, look?: ButtonLook): number => buttonWidth(words, largest(), look)

/** The name on a picture before and after, on the plate that a host leaves out where its side is narrower than that. */
export const plate = (side: number, all: readonly string[]): string =>
  all.find((words) => wordsWidth(words, 12) * largest() + 20 + 24 <= side) ?? all[all.length - 1]

/** What one does to a screen to say where: a finger taps, a mouse clicks, and on a page of the web nobody knows. */
export const pointing = (): string => (grows() ? 'Tap' : iii.env.platform === 'macos' ? 'Click' : 'Pick')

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

/** What an agent asks, where it has `lines` lines of letters of this size: the part that asks, unless all of it has room. */
export const askIn = (question: string, room: number, lines: number, size = 14): string => {
  const within = (times: number) => (words: string) => linesIn(room, words, size, times, lines) <= lines
  return askOf(question, within(largest()), within(1))
}

/** Beside a canvas on a fold an icon would take the room of the words. */
export const roomyIcon = (icon: string): string | undefined => (isTight() && grows() ? undefined : icon)

/** What stands beside a canvas. A tablet's is a little wider than a computer's: its largest letters need that. */
export const sideWidth = (): number => (!isRoomy() ? 264 : grows() ? 356 : 340)
/** The person put it away. A phone has it under the canvas, always. */
export const noSide = (): boolean => isWide() && !!isPutAway()
/** What it takes from the canvas, with the line between the two. */
export const sideTakes = (): number => (noSide() ? 0 : sideWidth() + 1)
/** A phone that lies down: the keyboard leaves one line of such a page. A tablet's may be as low when a canvas opens over one. */
export const isLying = (): boolean => grows() && isWide() && !isRoomy() && pageTall() < 480
/** What one writes with over the canvas: as wide as the panel, or a line that leaves half of the page to its place. */
export const overWidth = (): number => (isLying() ? (iii.env.width || 800) / 2 - 40 : sideWidth())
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

/** The app's bar over a page: as tall as its two lines, once the letters are that large. */
const bar: Tall = (times) => Math.max(56, 33.5 * times)
/** Of the window: what words that don't scroll may take with the largest letters, and what that leaves the screens. */
const [MOST, SCREENS] = [0.45, 0.2]
/** What is seen of the page while the keyboard is open: a tablet's takes half of the screen, and two thirds of a phone that lies down. */
const TYPING = { phone: 0.58, tablet: 0.48, lying: 0.34 }
/** No fold is as tall as this, and every tablet that stands upright is. */
const UPRIGHT = 1_000
/** The page while no keyboard was open: Android's is as tall with one, Apple's says that it is shorter. */
let page = { w: 0, h: 0 }
export function pageTall(): number {
  const [w, h] = [iii.env.width || 390, iii.env.height || 844]
  if (w !== page.w || h > page.h) page = { w, h }
  return page.h
}
const typingRoom = (): number =>
  Math.min(
    iii.env.height || 844,
    pageTall() * TYPING[isLying() ? 'lying' : isRoomy() || (isWide() && pageTall() > UPRIGHT) ? 'tablet' : 'phone'],
  )
/** What the keyboard took on pages that are so wide, and how tall the surface was before, with what is over and under it. */
const took = new Map<number, { by: number; of?: number }>()
/** What it takes: as much as it was seen to, and until then as much as most do. */
export const keysTake = (): number => took.get(iii.env.width)?.by ?? pageTall() - typingRoom()
/** It came, and took `by` of a surface that was `of` tall, with what is over and under it. */
export const keysTook = (by: number, of: number): void => void took.set(iii.env.width, { by, of })
/** None came where none was seen before: one types on a keyboard of its own there. */
export const noKeys = (): void => {
  if (!took.has(iii.env.width)) took.set(iii.env.width, { by: 0 })
}
/** Whether it is open over a surface that is `high` by now, with what is over and under it. */
export const keysAreOpen = (high: number): boolean =>
  (took.get(iii.env.width)?.of ?? pageTall()) - high > keysTake() / 2
/** What is left for words over `rest` and the keyboard, with the largest letters or those that are `times` as large. */
export const overKeys = (rest: Tall, times = largest()): number => typingRoom() - bar(times) - rest(times)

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
 * nothing to share; `times`: how large the letters may be there.
 */
export function placeOf(
  words: Tall,
  rest: Tall,
  {
    typing = false,
    cap,
    alone = false,
    times = largest(),
  }: { typing?: boolean; cap?: number; alone?: boolean; times?: number } = {},
): Place {
  const window = iii.env.height || 844
  const left = typing ? overKeys(rest, times) : window * (1 - SCREENS) - bar(times) - rest(times)
  const most = Math.min(window * MOST, left)
  const upTo = Math.min(most, cap ?? most)
  if (words(times) <= upTo) return {}
  // In a place of its own a line of them is whole.
  const usual = Math.max(Math.ceil(words(1)), alone ? 20 * times : 0)
  if (usual <= upTo) return { height: usual }
  // No line of the usual size is seen in half, and one is always there.
  if (alone) return { height: Math.max(1, Math.floor(upTo / 20)) * 20 }
  if (cap && cap <= most) return { height: cap }
  const shared = window - bar(1) - rest(1)
  return { weight: usual * 2 < shared ? Math.ceil((usual / (shared - usual)) * 100) / 100 : 1 }
}
