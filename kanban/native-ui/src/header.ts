/**
 * What the header has room for, in dp. The buttons are of a fixed size; the
 * project's name is what gives way, down to a width most names fit in. Under
 * it something else goes: the search is a button, the lanes are behind the ⋮
 * (the time on screen under the headline), and the views stand under the bar.
 */

import { createMemo, createRoot } from '@iii-dev/native-ui'
import { which } from './boards'
import { view } from './choices'
import { groupings } from './lanes'
import { subject } from './pulse'
import { inbox, meta, remote } from './state'
import { isWide, room } from './ui'

/** The page's sides, the button that makes things, the ⋮ and one of the app's own. */
const FIXED = 32 + 95 + 44 + 44
/** A button of the bar. */
export const SIGN = 44
const FIELD = 220
/** The four views and the gap before them: 306 on a computer, 334 on an iPad, up to 345 on Android. */
export const VIEWS_ROOM = 354
/**
 * A picker with the space at its sides, by how many it has: the widest of the hosts, for the letters are not of one width.
 * Three lanes are 256 on a computer, 276 on an iPad and up to 285 on Android, which draws two in 135 and the spans in 168.
 */
const LANES = [0, 0, 150, 300]
const SPAN = 190
/** The least a name is given beside them, and the most. */
const NAME = 200
const MOST = 360

export interface Header {
  /** Each is in the bar, or in its other place. */
  views: boolean
  picker: boolean
  field: boolean
  name: number
}

/** `signs`: the buttons that are only there sometimes. */
export function headerOf(wide: boolean, width: number, picker: number, signs = 0): Header {
  // A phone: the search, the +, the ⋮ and the page's sides.
  if (!wide) return { views: false, picker: false, field: false, name: width - 190 - signs * SIGN }
  let left = width - FIXED - SIGN - signs * SIGN
  const take = (dp: number) => {
    const fits = dp > 0 && left - dp >= NAME
    if (fits) left -= dp
    return fits
  }
  const views = take(VIEWS_ROOM)
  const besides = views && take(picker)
  return { views, picker: besides, field: views && take(FIELD - SIGN), name: Math.min(MOST, left) }
}

/** What stands beside the search for this view, if it has a picker. */
const pickerRoom = () => {
  if (view() === 'board' && meta()) return LANES[groupings().length]
  return view() === 'timeline' && subject() === '' ? SPAN : 0
}

/** Where this machine has a team's board next to its own: which one it is, is a button. */
export const isTwo = () => !!remote() || which() === 'team'
/** What of the inbox nobody read yet: a button while there is any. */
export const unread = () => inbox()?.unread ?? 0

export const header = createRoot(() =>
  createMemo(() => headerOf(isWide(), room(), pickerRoom(), Number(isTwo()) + Number(unread() > 0))),
)
