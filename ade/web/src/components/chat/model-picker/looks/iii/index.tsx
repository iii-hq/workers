import { allControls } from '../../effort-controls'
import type { OfferedLook, PickerLook } from '../look'
import { radioLevels } from '../RadioLevels'
import { Columns } from './Columns'
import { EffortHeading } from './EffortHeading'
import { LevelRow } from './LevelRow'
import { Options } from './OptionRows'
import { PickerLine } from './PickerLine'
import { Preview } from './Preview'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

const look: PickerLook = {
  list: { starred: 'Starred', short: 12, first: 8 },
  chromeUnits: 20.5,
  classes: {
    docked:
      'flex-col max-sm:h-auto max-sm:min-h-72 max-sm:w-full max-sm:shrink-0 max-sm:grow max-sm:basis-72',
    alone: 'flex-col max-sm:w-full',
    body: 'h-108',
    // Its heading stands beside the others, under the search.
    effort: 'w-59 pt-11 pr-2 pl-4 max-sm:h-72 max-sm:pt-2 max-sm:pl-2',
    effortList: 'pb-2',
    note: 'px-4 pb-2',
    notices: 'p-1',
  },
  Columns,
  Line: PickerLine,
  EffortHeading,
  Levels: radioLevels(
    LevelRow,
    'flex shrink-0 flex-col gap-0.5 max-sm:ml-36',
  ),
  controlsOf: allControls,
  Options,
  LastLine: ({ children }) => (
    <div className="flex shrink-0 items-center">{children}</div>
  ),
  Manage: null,
  Footer: null,
}

/** Columns by space, what is chosen by weight, one line through it. */
export const LINE: OfferedLook = {
  id: 'iii',
  title: 'Line',
  description: 'One line through harness, model and effort',
  Preview,
  look,
}
