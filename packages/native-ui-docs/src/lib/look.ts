/** How each group of components looks on the site: its colour, its icon, what it does in a few words, and the one that stands for it. */

import type { IconComponent } from '@iii-workers/icons'
import {
  AppWindow,
  Braces,
  ChartLine,
  ChartPie,
  CirclePlay,
  Clock,
  LayoutGrid,
  Rows3,
  Shapes,
  SlidersHorizontal,
  Smartphone,
  Type,
  Users,
} from '@iii-workers/icons'
import { groupOf } from './catalog'
import type { Hue } from './hues'

export interface GroupLook {
  hue: Hue
  icon: IconComponent
  verb: string
  /** The component whose picture the group's card shows. */
  shows: string
}

export const LOOK: Record<string, GroupLook> = {
  layout: { hue: 'blue', icon: LayoutGrid, verb: 'Puts it in place', shows: 'Tiles' },
  content: { hue: 'orange', icon: Type, verb: 'Says it', shows: 'StatusPanel' },
  media: { hue: 'pink', icon: CirclePlay, verb: 'Plays it', shows: 'HtmlView' },
  canvas: { hue: 'fuchsia', icon: Shapes, verb: 'Lays it out', shows: 'Canvas' },
  people: { hue: 'cyan', icon: Users, verb: 'Who, when and how', shows: 'CodeView' },
  input: { hue: 'purple', icon: SlidersHorizontal, verb: 'Asks you', shows: 'Sentence' },
  collection: { hue: 'indigo', icon: Rows3, verb: 'Holds thousands', shows: 'Lanes' },
  data: { hue: 'green', icon: ChartLine, verb: 'Draws the numbers', shows: 'Chart' },
  parts: { hue: 'yellow', icon: ChartPie, verb: 'How far it is', shows: 'Ring' },
  time: { hue: 'teal', icon: Clock, verb: 'Keeps the time', shows: 'Timeline' },
  values: { hue: 'lime', icon: Braces, verb: 'Opens any value', shows: 'ValueView' },
  chrome: { hue: 'orange', icon: AppWindow, verb: 'Holds it all', shows: 'ListDetail' },
  widgets: { hue: 'pink', icon: Smartphone, verb: 'Lives on the Home', shows: 'Widget' },
}

export const OTHER_LOOK: GroupLook = { hue: 'blue', icon: LayoutGrid, verb: '', shows: 'Column' }

/** The look of a component's group. */
export const lookOf = (type: string): GroupLook => LOOK[groupOf(type).id] ?? OTHER_LOOK
