import { allControls } from '../../effort-controls'
import type { PickerLook } from '../look'
import { Columns } from './Columns'
import { EffortHeading } from './EffortHeading'
import { LevelRow } from './LevelRow'
import { Options } from './OptionRows'
import { PickerLine } from './PickerLine'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

/** iii's own: columns by space, what is chosen by weight, one line through it. */
export const III_LOOK: PickerLook = {
  words: { starred: 'Starred' },
  chromeUnits: 20.5,
  classes: {
    docked:
      'flex-col max-sm:h-auto max-sm:min-h-64 max-sm:w-full max-sm:shrink-0 max-sm:grow max-sm:basis-64',
    alone: 'flex-col max-sm:w-full',
    body: 'h-108',
    // Its heading stands beside the others, under the search.
    effort: 'w-59 pt-11 pr-2 pl-4 max-sm:h-72 max-sm:pt-2 max-sm:pl-2',
    effortList: 'pb-2',
    // On a phone they start where the models above them do; the options have the whole row.
    levels: 'flex shrink-0 flex-col gap-0.5 max-sm:ml-36',
    noLevels: 'max-sm:ml-36',
  },
  Columns,
  Line: PickerLine,
  EffortHeading,
  LevelRow,
  controlsOf: allControls,
  Options,
  LastLine: ({ children }) => (
    <div className="flex shrink-0 items-center">{children}</div>
  ),
  Footer: null,
}
