import type { CSSProperties } from 'react'
import { LiveRegion } from '@/components/ui/LiveRegion'
import { usePickerLook } from '@/lib/model-picker-look'
import { cn } from '@/lib/utils'
import type { ModelPickerContentProps } from './lib/picker-props'
import { LOOKS } from './looks'
import { Combobox } from './ui/combobox'
import { usePicker } from './use-picker'

/** The picker without its popup: one inside, drawn by the look one chose. */
export function ModelPickerContent(props: ModelPickerContentProps) {
  const look = usePickerLook()
  const { Columns, Line, classes, chromeUnits, words } = LOOKS[look]
  const picker = usePicker(props, words.starred)
  return (
    <div
      ref={picker.contentRef}
      className={cn(
        'relative flex overflow-hidden',
        props.docked
          ? classes.docked
          : cn(
              'max-h-(--picker-max-h) max-w-(--available-width,100%)',
              classes.alone,
              picker.isSearching ? 'h-(--picker-h)' : 'min-h-(--picker-min-h)',
            ),
      )}
      // Docked, the popup sets the height; a minimum here would overflow short windows.
      style={
        {
          // None is measured when it opened on a search.
          '--picker-h': picker.searchHeight
            ? `${picker.searchHeight}px`
            : 'var(--picker-min-h)',
          // By itself it sees to the room there is; docked, what is around it.
          '--picker-max-h':
            'min(calc(var(--spacing) * 86.5), var(--available-height, 100dvh))',
          '--picker-min-h': `min(calc(var(--spacing) * ${picker.rowUnits + chromeUnits} + 1px), var(--picker-max-h))`,
        } as CSSProperties
      }
      data-model-picker-content
      data-picker-look={look}
      data-model-tab={picker.isSearching ? 'search' : picker.tab}
    >
      {!props.docked && Line ? <Line within={picker.contentRef} /> : null}
      <LiveRegion announcement={picker.announcement} />
      <Combobox<string, boolean>
        inline
        open
        virtualized
        filter={null}
        {...picker.combobox}
      >
        <Columns picker={picker} />
      </Combobox>
    </div>
  )
}
