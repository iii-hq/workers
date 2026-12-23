/**
 * Square boxes the catalogue has no piece for: it rounds everything it fills.
 * A picture has one color for both themes, because every host of the iii app
 * says `dark` whatever its theme is: a grey and a red that read on black and
 * on white. What must have the ink itself is not a picture (ui/release.tsx).
 */

import { type Hue, Image } from '@iii-dev/native-ui'
import { picture, type Rect } from '../model/png'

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
  of: readonly Rect[]
  label?: string
  testTag?: string
  onPress?: () => void
}) => (
  <Image
    testTag={props.testTag}
    onPress={props.onPress}
    a11yLabel={props.label}
    src={shape(COLOR[props.color] + (props.tint ? '59' : ''), props.width, props.height, props.of)}
    fit="contain"
    width={props.width}
    height={props.height}
  />
)
