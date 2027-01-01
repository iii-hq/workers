/**
 * How a short text lies on the picture. The screen and the painted picture
 * both ask here, so its lines break at the same words on both. A text is
 * always whole: it wraps at the picture's width and moves in from its edges.
 */

import { type Box, clamp, type Mark, markBox, markKind, type Size } from './marks'

/** As much as one text holds. */
export const MAX_TEXT = 200
export const TEXT_WEIGHT = 600
export const TEXT_FAMILY = 'system-ui, sans-serif'
/** From one line to the next, in letter heights. */
const LINE_HEIGHT = 1.2
/** Where the letters stand in their line, from its top. */
const BASELINE = 0.95
/** The white rim that keeps the letters readable on any picture. */
export const TEXT_RIM = 0.2

/** How wide `text` is with letters of `size`. */
export type Measure = (text: string, size: number) => number

let segmenter: Intl.Segmenter | undefined

/** The letters as a reader counts them: an emoji of several people is one, and
 * so is a letter with its accents. */
function lettersOf(text: string): string[] {
  segmenter ??= new Intl.Segmenter(undefined, { granularity: 'grapheme' })
  return Array.from(segmenter.segment(text), ({ segment }) => segment)
}

/** A text as it is kept: without the space around it, which nobody sees, and
 * no longer than one may be. A field lets more through while an input method
 * composes. */
export function keptText(text: string): string {
  const words = text.trim()
  if (words.length <= MAX_TEXT) return words
  const upTo = (letters: Iterable<string>) => {
    let kept = ''
    for (const letter of letters) {
      if (kept.length + letter.length > MAX_TEXT) break
      kept += letter
    }
    return kept
  }
  // One letter with hundreds of accents has to be cut after all.
  return (upTo(lettersOf(words)) || upTo(words)).trimEnd()
}

let ruler: CanvasRenderingContext2D | null | undefined

const measureText: Measure = (text, size) => {
  if (ruler === undefined) {
    ruler = typeof document === 'undefined' ? null : document.createElement('canvas').getContext('2d')
  }
  if (!ruler) return text.length * size * 0.55
  ruler.font = `${TEXT_WEIGHT} ${size}px ${TEXT_FAMILY}`
  return ruler.measureText(text).width
}

/** The text's place and lines, in `view` pixels. */
export interface TextBlock {
  left: number
  top: number
  width: number
  height: number
  size: number
  /** Each line with the height its letters stand on. */
  lines: { words: string; baseline: number }[]
}

/** The words in lines that fit; only a word that doesn't fit alone is cut. */
function linesOf(text: string, fits: (line: string) => boolean): string[] {
  const lines: string[] = []
  let line = ''
  for (const word of text.trim().split(/\s+/)) {
    const longer = line ? `${line} ${word}` : word
    if (fits(longer)) {
      line = longer
      continue
    }
    if (line) lines.push(line)
    line = ''
    for (const letter of lettersOf(word)) {
      if (line && !fits(line + letter)) {
        lines.push(line)
        line = ''
      }
      line += letter
    }
  }
  return [...lines, line]
}

export function textBlock(mark: Mark, view: Size, measure: Measure = measureText): TextBlock {
  const size = mark.size ?? textSize(view)
  const rim = (size * TEXT_RIM) / 2
  const most = view.width - rim * 2
  const words = linesOf(mark.text ?? '', (line) => measure(line, size) <= most)
  const width = Math.min(most, Math.max(...words.map((line) => measure(line, size))))
  const height = words.length * size * LINE_HEIGHT
  const left = clamp(mark.x * view.width, rim, view.width - rim - width)
  const top = clamp(mark.y * view.height, rim, view.height - rim - height)
  return {
    left,
    top,
    width,
    height,
    size,
    lines: words.map((line, i) => ({ words: line, baseline: top + (i * LINE_HEIGHT + BASELINE) * size })),
  }
}

/** What of the picture a mark takes up, as fractions. */
export function boxOf(mark: Mark, view: Size, measure?: Measure): Box {
  if (markKind(mark) !== 'text') return markBox(mark)
  const { left, top, width, height } = textBlock(mark, view, measure)
  return {
    left: left / view.width,
    top: top / view.height,
    right: (left + width) / view.width,
    bottom: (top + height) / view.height,
  }
}

/** The text as it is kept, with its place where it is seen, once it had to
 * move in. */
export function settledText<M extends Mark>(mark: M, view: Size, measure?: Measure): M {
  const kept = { ...mark, text: keptText(mark.text ?? '') }
  const box = boxOf(kept, view, measure)
  return { ...kept, x: box.left, y: box.top }
}

/** The longest side, but of a long screenshot only as much as fits on a screen
 * with its width: its length says nothing about the size of what is in it. */
const reach = (view: Size) => Math.min(Math.max(view.width, view.height), Math.min(view.width, view.height) * 2)

/** Letters and lines are as large as the picture asks for: readable on a
 * photo of 4000 pixels as on a small screenshot. */
export const textSize = (view: Size): number => Math.max(12, Math.round(reach(view) / 24))
export const lineWidth = (view: Size): number => Math.max(2, Math.round(reach(view) / 160))
