/**
 * Taken from T3 Code (https://github.com/pingdotgg/t3code, commit 72387102edd),
 * MIT License, Copyright (c) 2026 T3 Tools Inc.; see ade/NOTICE.
 */
import { cn } from '@/lib/utils'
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
import { SearchInput } from './SearchInput'

/** The harness rail, and beside it the search over the rows. */
export function Columns({ picker }: { picker: Picker }) {
  const inFavorites = picker.tab === FAVORITES_TAB && !picker.isSearching
  // A search goes over all harnesses: the rail makes room for it.
  const rail = picker.isSearching ? null : picker.harnesses
  return (
    <>
      {rail ? <ModelPickerSidebar {...rail} /> : null}
      <div
        className={cn(
          'flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-muted/40',
          rail && 'border-l border-border/70',
        )}
      >
        <SearchInput {...picker.search} />
        <ModelPickerList
          {...picker.list}
          className="py-2.5 pr-1.5 pl-3"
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
                  <SubProviderSectionRow index={index} section={row.section} />
                )
              case 'model':
                return (
                  <ModelListRow
                    index={index}
                    {...row}
                    inFavorites={inFavorites}
                  />
                )
              default:
                return null
            }
          }}
        />
        <ModelPickerProviderNotices
          {...picker.notices}
          emptyLabel={inFavorites ? 'No favorites yet' : 'No models found'}
        />
        <PickerHarnessNotices {...picker.harnessNotices} />
        {picker.foot}
      </div>
    </>
  )
}
