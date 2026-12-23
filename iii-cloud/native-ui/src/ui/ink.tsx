/**
 * Square boxes the catalogue has no piece for: it rounds everything it fills.
 * A picture has one color for both themes, because every host of the iii app
 * says `dark` whatever its theme is: a grey and a red that read on black and
 * on white. What must have the ink itself is not a picture (ui/release.tsx).
 */

import { Image } from '@iii-dev/native-ui'
import { picture, type Rect } from '../model/png'

const COLOR = { grey: '#808080', red: '#E5484D' } as const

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
  color: keyof typeof COLOR
  width: number
  height: number
  of: readonly Rect[]
  label?: string
  testTag?: string
}) => (
  <Image
    testTag={props.testTag}
    a11yLabel={props.label}
    src={shape(COLOR[props.color], props.width, props.height, props.of)}
    fit="contain"
    width={props.width}
    height={props.height}
  />
)
