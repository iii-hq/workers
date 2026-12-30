import { LayoutGrid } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { allControls } from '../../effort-controls'
import type { OfferedLook, PickerLook } from '../look'
import { Columns } from './Columns'
import { Effort } from './Effort'
import { ManageModels } from './ManageModels'
import { Options } from './Options'
import { Preview } from './Preview'

// viewport: phone chrome — the max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, 16px text), not pane layout; see
// viewport-breakpoint-conformance.test.ts.

const look: PickerLook = {
  list: { starred: null, stars: 5, short: 5, first: 5 },
  chromeUnits: 14,
  classes: {
    // The thin column runs down beside the effort too, so not cut off here.
    // In a short window the list gives way first, down to its search and two
    // rows, and then the effort scrolls.
    docked: 'static min-h-35 shrink-[999] flex-col overflow-visible',
    alone: 'w-111 flex-col max-sm:w-full',
    body: 'w-111 flex-col max-sm:w-full',
    effort: 'ml-11 border-t border-edge sm:shrink max-sm:w-auto',
    effortList: 'px-3 pt-2.5 pb-1.5',
    note: 'border-t border-edge px-3 py-2',
    notices: 'px-3 py-2',
  },
  Columns,
  Line: null,
  EffortHeading: () => null,
  Levels: Effort,
  // On and off are no scale.
  controlsOf: (selects, toggles) => {
    const { effort, others } = allControls(selects, toggles)
    return effort?.kind === 'boolean'
      ? { effort: null, others: [effort, ...others] }
      : { effort, others }
  },
  Options,
  LastLine: ({ children, onManage }) => (
    // Of who serves the model only the "i": its words are in there.
    <div className="flex h-11 shrink-0 items-center border-t border-edge px-1.5 max-sm:[&_fieldset>[aria-hidden]]:hidden [&_[data-model-details-trigger]_.truncate]:sr-only">
      {onManage ? (
        <Button
          type="button"
          variant="quiet"
          className="shrink-0"
          onClick={onManage}
        >
          <LayoutGrid aria-hidden className="size-4" />
          Manage models
        </Button>
      ) : null}
      {children}
    </div>
  ),
  Manage: ManageModels,
  Footer: null,
}

/** The console's own: a search, the starred models, and the effort as a slider. */
export const CLASSIC: OfferedLook = {
  id: 'classic',
  title: 'Classic',
  description: 'Your starred models, and the effort as a slider',
  Preview,
  look,
}
