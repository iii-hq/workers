/**
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { columnControls } from '../../effort-controls'
import type { PickerLook } from '../look'
import { Columns } from './Columns'
import { EffortHeading } from './EffortHeading'
import { LevelRow } from './LevelRow'
import { Options } from './OptionRows'
import { PickerFooter } from './PickerFooter'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

/** T3 Code's: a rail of logos, a tick beside what is chosen, speed at the foot. */
export const T3_LOOK: PickerLook = {
  words: { starred: 'Favorites' },
  chromeUnits: 15.5,
  classes: {
    docked:
      'w-screen max-w-90 max-sm:h-auto max-sm:min-h-64 max-sm:shrink-0 max-sm:grow max-sm:basis-64 max-sm:w-full max-sm:max-w-none',
    alone: 'w-90 max-sm:w-full',
    body: 'h-94',
    effort:
      'w-48 border-l border-border/70 bg-muted/40 max-sm:h-64 max-sm:border-t max-sm:border-l-0',
    // The top puts the first level on the same line as the first model.
    effortList: 'gap-0.5 px-2 pt-2.5 pb-1.5',
    levels: 'flex flex-col gap-0.5',
    noLevels: '',
  },
  Columns,
  Line: null,
  EffortHeading,
  LevelRow,
  controlsOf: columnControls,
  Options,
  LastLine: ({ children }) => (
    <div className="flex shrink-0 items-center border-t border-edge">
      {children}
    </div>
  ),
  Footer: PickerFooter,
}
