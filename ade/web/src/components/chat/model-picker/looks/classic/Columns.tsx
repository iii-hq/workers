import { Combobox as ComboboxPrimitive } from '@base-ui/react/combobox'
import { Search } from '@iii-workers/icons'
import { cn } from '@/lib/utils'
import { ModelPickerList } from '../../ModelPickerList'
import { ModelPickerProviderNotices } from '../../ModelPickerProviderNotices'
import type { Picker } from '../../use-picker'
import { Rail } from './Rail'
import { Row } from './Rows'

// viewport: phone chrome — the max-sm utilities here are the console's
// phone-vs-desktop presentation (sheet width, 16px text), not pane layout; see
// viewport-breakpoint-conformance.test.ts.

/** The search over one list, and the thin column of who can run the chat. */
export function Columns({ picker }: { picker: Picker }) {
  return (
    <>
      {picker.harnesses ? <Rail harnesses={picker.harnesses} /> : null}
      <div
        className={cn(
          'flex min-h-0 flex-1 flex-col',
          picker.harnesses && 'ml-11',
        )}
      >
        {/* biome-ignore lint/a11y/noLabelWithoutControl: the input inside is its control */}
        <label className="flex h-11 shrink-0 cursor-text items-center gap-2 border-b border-edge px-3">
          <Search aria-hidden className="size-4 shrink-0 text-ink-faint" />
          <ComboboxPrimitive.Input
            {...picker.search}
            aria-label={picker.search.placeholder}
            data-slot="combobox-input"
            autoCapitalize="none"
            autoCorrect="off"
            spellCheck={false}
            // 16px on a phone, or the browser zooms in on the field.
            className="h-9 min-w-0 flex-1 bg-transparent text-sm text-ink outline-none placeholder:text-ink-faint max-sm:text-base"
          />
        </label>
        {/* Five rows and the way to all of them. A sixth, such as the chat's own
            model, must not push that out of sight; asked for all, it takes more. */}
        <div
          className={cn(
            'flex min-h-24 flex-col',
            picker.isWholeList
              ? 'h-82'
              : picker.firstRows > 5
                ? 'h-75.5 pointer-coarse:h-85'
                : 'h-65 pointer-coarse:h-73',
          )}
        >
          <ModelPickerList
            {...picker.list}
            className="p-1.5"
            renderItem={(key, index) => (
              <Row
                row={picker.rowOf(key)}
                index={index}
                isSearching={picker.isSearching}
              />
            )}
          />
          <ModelPickerProviderNotices
            {...picker.notices}
            emptyLabel="No models found"
          />
        </div>
        {picker.foot}
      </div>
    </>
  )
}
