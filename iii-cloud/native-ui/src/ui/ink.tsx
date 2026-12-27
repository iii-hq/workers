/**
 * Square boxes, which the catalogue has no piece for: it rounds everything it
 * fills, and its Box has nothing behind what is in it. So a box in the ink is
 * a letter of the code face (`Ink`), as only letters have the theme's ink, and
 * any other is a picture (`Boxes`): one color for both themes, because every
 * host of the iii app says `dark` whatever its theme is, a grey and a red that
 * read on black and on white. No letter that is a drawing is written anywhere
 * else. A picture without a `label` is silent for a screen reader.
 */

import { type Hue, Image, iii, Text, type Tone } from '@iii-dev/native-ui'
import { picture, type Rect } from '../model/png'
import { inHand } from './field'

const COLOR = {
  grey: '#808080',
  red: '#E5484D',
  // The app's own colors for things, between what it draws on black and on white.
  blue: '#3B82F6',
  purple: '#8B5CF6',
  teal: '#0FA594',
  green: '#1FAE56',
  amber: '#CF9A08',
  rose: '#F43F5E',
} as const satisfies Record<Exclude<Hue, 'none'> | 'grey' | 'red', string>
export type InkColor = keyof typeof COLOR

/** The same few shapes come back all over a page: each is made once. */
const made = new Map<string, string>()
function shape(color: string, w: number, h: number, rects: readonly Rect[]): string {
  const key = `${color} ${w} ${h} ${rects.map((r) => `${r.x},${r.y},${r.w},${r.h},${r.edge ?? 0}`).join(' ')}`
  let src = made.get(key)
  if (!src) {
    if (made.size > 200) made.clear()
    src = picture(w, h, rects, color)
    made.set(key, src)
  }
  return src
}

/** Boxes of one color, in a picture `width` by `height` dp. */
export const Boxes = (props: {
  color: InkColor
  /** It lets through what is under it: a surface that words stand on. */
  tint?: boolean
  width: number
  height: number
  /** None: all of it is one box. */
  of?: readonly Rect[]
  label?: string
  testTag?: string
  onPress?: () => void
}) => (
  <Image
    testTag={props.testTag}
    onPress={props.onPress}
    a11yLabel={props.label}
    src={shape(
      COLOR[props.color] + (props.tint ? '59' : ''),
      props.width,
      props.height,
      props.of ?? [{ x: 0, y: 0, w: props.width, h: props.height }],
    )}
    fit="contain"
    width={props.width}
    height={props.height}
  />
)

/** Of the size of a letter: how tall `b` is, how wide, and a line of it from `BIG` on; under it a line holds all of it. */
const [FACE, WIDE, LINE, BIG] = [1.32, 0.6, 1.1, 32]
/**
 * On a computer a letter is cut at its line: there a big one is 1.1 of its size
 * tall. On a phone and a tablet it is all of the letter, 1.32 (55.4 pt at 42 on
 * an iPhone, 86 dp at 65 on Android, where a line alone is as tall as what is
 * in it): over the next brick and the number on top. So there it is made this
 * much smaller, and what stands beside it as a picture as much narrower: the
 * one place that knows.
 */
export const fit = (size: number): number => (size >= BIG && inHand() ? LINE / FACE : 1)
/** How far over its line an iPhone draws it, of its size (7.7 pt at 42): its line stays as low as it was. */
const OVER = 0.183
/** The letter that is a box `h` tall: its size, and how wide the box is. */
export function letterOf(h: number): { size: number; w: number } {
  const size = h / LINE >= BIG ? h / LINE : h / FACE
  return { size, w: Math.round(size * WIDE * fit(size)) }
}

/**
 * Boxes in the ink: `b` is a whole one, `d` the dot over it, and `/` goes on
 * under it. Its `label` is a word, never missing: without one a screen reader
 * reads the letter. It is null only where what is around it says all of it.
 * Lines on each other are never `BIG`: there the next one covers the dot.
 * Pressed, it is as wide as a finger; `of` may begin with a number then, so
 * that both are one thing to press and to hear.
 */
export const Ink = (props: {
  of: string
  size?: number
  tone?: Tone
  label: string | null
  /** Its lines touch: a body goes on without a gap. */
  close?: boolean
  testTag?: string
  onPress?: () => void
}) => {
  const by = () => fit(props.size ?? 0)
  const size = () => props.size && props.size * by()
  const over = () => (by() < 1 && iii.env.platform !== 'android' ? Math.round(OVER * (size() as number)) : 0)
  const one = () => !props.of.includes('/')
  return (
    <Text
      testTag={props.testTag}
      a11yLabel={props.label ?? undefined}
      role={props.close ? 'micro' : 'codeSmall'}
      size={size()}
      padding={[over(), props.onPress ? 12 : 0, 0, props.onPress ? 12 : 0]}
      align="center"
      onPress={props.onPress}
      tone={props.tone}
      maxLines={one() ? 1 : undefined}
      overflow={one() ? 'clip' : undefined}
    >
      {props.of.replace(/b/g, '█').replace(/d/g, '▃').replace(/\//g, '\n')}
    </Text>
  )
}
