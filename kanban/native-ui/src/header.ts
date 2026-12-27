/**
 * What the header has room for, in dp. The buttons are of a fixed size; the
 * project's name is what gives way, down to a width most names fit in. Under
 * it something else goes: the search is a button, the lanes are behind the ⋮
 * (the time on screen under the headline), and the views stand under the bar.
 */

import { createMemo, createRoot } from '@iii-dev/native-ui'
import { GROUPS, view } from './choices'
import { groupings } from './lanes'
import { subject } from './pulse'
import { meta } from './state'
import { isWide, room } from './ui'

/** The page's sides, the button that makes things, the ⋮ and one of the app's own. */
const FIXED = 32 + 95 + 44 + 44
const SIGN = 44
const FIELD = 220
/** The four views; letters a size larger still fit. */
export const VIEWS_ROOM = 340
const PICKERS = { board: 260, timeline: 180 }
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

export function headerOf(wide: boolean, width: number, picker: number): Header {
  // A phone: the search, the +, the ⋮ and the page's sides.
  if (!wide) return { views: false, picker: false, field: false, name: width - 190 }
  let left = width - FIXED - SIGN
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
  if (view() === 'board' && meta()) return (PICKERS.board * GROUPS.filter((g) => groupings().includes(g.id)).length) / 3
  return view() === 'timeline' && subject() === '' ? PICKERS.timeline : 0
}

export const header = createRoot(() => createMemo(() => headerOf(isWide(), room(), pickerRoom())))
