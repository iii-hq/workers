import { PickerHarnessNotices } from '../../../HarnessNotice'
import { FAVORITES_TAB } from '../../lib/picker-rows'
import { ModelPickerList } from '../../ModelPickerList'
import { ModelPickerProviderNotices } from '../../ModelPickerProviderNotices'
import type { Picker } from '../../use-picker'
import { ModelListRow } from './ModelListRow'
import {
  AllModelsRow,
  LegacySectionRow,
  SubProviderSectionRow,
} from './ModelPickerSectionRow'
import { ModelPickerSidebar } from './ModelPickerSidebar'
import { PickerHeading } from './PickerHeading'
import { SearchInput } from './SearchInput'

// viewport: phone chrome — the sm and max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, stacked columns, 16px text), not
// pane layout; see viewport-breakpoint-conformance.test.ts.

/** The search over two columns: the harnesses, and the models of one. */
export function Columns({ picker }: { picker: Picker }) {
  const isStarred = picker.tab === FAVORITES_TAB && !picker.isSearching
  return (
    <>
      <SearchInput {...picker.search} />
      <div className="relative flex min-h-0 flex-1">
        {picker.harnesses ? <ModelPickerSidebar {...picker.harnesses} /> : null}
        <div className="flex w-62 min-w-0 shrink-0 flex-col pr-0.5 pl-4 max-sm:w-auto max-sm:flex-1">
          <PickerHeading>
            {picker.isSearching
              ? `${picker.found} found`
              : isStarred
                ? 'Starred'
                : 'Model'}
          </PickerHeading>
          <ModelPickerList
            {...picker.list}
            className="pb-2"
            renderItem={(key, index) => {
              const row = picker.rowOf(key)
              switch (row?.kind) {
                case 'older':
                  return (
                    <LegacySectionRow
                      index={index}
                      rowKey={key}
                      isExpanded={row.isExpanded}
                    />
                  )
                case 'all':
                  return (
                    <AllModelsRow
                      index={index}
                      rowKey={key}
                      isExpanded={row.isExpanded}
                      count={row.count}
                    />
                  )
                case 'section':
                  return (
                    <SubProviderSectionRow
                      index={index}
                      section={row.section}
                    />
                  )
                case 'model':
                  return (
                    <ModelListRow
                      index={index}
                      {...row}
                      mixed={picker.isSearching || isStarred}
                    />
                  )
                default:
                  return null
              }
            }}
          />
          <ModelPickerProviderNotices
            {...picker.notices}
            emptyLabel={
              isStarred ? 'Star a model to keep it here' : 'No models found'
            }
          />
          <PickerHarnessNotices {...picker.harnessNotices} />
        </div>
      </div>
      {picker.foot}
    </>
  )
}
