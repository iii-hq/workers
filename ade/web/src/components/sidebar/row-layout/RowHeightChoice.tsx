/**
 * From T3 Code (apps/web/src/components/settings/SidebarRowLayoutRow.tsx at
 * 72387102edd). Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: its own radio and tokens, and a file of its own.
 */
import { RadioGroup, RadioGroupItem } from '@/components/shadcn/radio-group'
import { cn } from '@/lib/utils'

// viewport: phone chrome — the choices stack in the phone's dialog.

/** Two sketched choices: rows that fold empty lines, or rows that all keep every line. */
export function RowHeightChoice({
  same,
  onSameChange,
}: {
  same: boolean
  onSameChange: (same: boolean) => void
}) {
  return (
    <section className="flex flex-col gap-2">
      <span id="sidebar-row-height-label" className="text-xs text-ink-faint">
        Row height
      </span>
      <RadioGroup
        aria-labelledby="sidebar-row-height-label"
        value={same ? 'same' : 'fit'}
        onValueChange={(value) => onSameChange(value === 'same')}
        className="grid-cols-1 sm:grid-cols-2"
      >
        {(['fit', 'same'] as const).map((choice) => (
          // biome-ignore lint/a11y/noLabelWithoutControl: the radio in it is its control.
          <label
            key={choice}
            className={cn(
              'flex cursor-pointer items-center gap-3 rounded-lg border p-2.5 text-sm',
              (choice === 'same') === same
                ? 'border-ring/60 bg-surface-selected'
                : 'border-border',
            )}
          >
            <HeightSketch same={choice === 'same'} />
            <RadioGroupItem value={choice} />
            {choice === 'same' ? 'Same height' : 'Fit each chat'}
          </label>
        ))}
      </RadioGroup>
    </section>
  )
}

// Lines each sketched chat has: one full, one with only a title, one without a last line.
const SKETCH_ROWS = [
  { key: 'full', lines: [true, true, true] },
  { key: 'title-only', lines: [false, true, false] },
  { key: 'no-last-line', lines: [true, true, false] },
] as const
const SKETCH_LINES = ['project', 'title', 'details'] as const
const SKETCH_LINE_WIDTHS = ['w-3/5', 'w-full', 'w-4/5'] as const

function HeightSketch({ same }: { same: boolean }) {
  // Fit each chat drops a chat's empty lines; Same height keeps them as blank space.
  return (
    <span
      aria-hidden
      className="flex w-24 shrink-0 flex-col gap-1 rounded-md bg-muted p-1.5 ring-1 ring-border ring-inset"
    >
      {SKETCH_ROWS.map(({ key, lines }) => (
        <span
          key={key}
          className="flex flex-col gap-1 rounded-sm bg-background px-2 py-1.5 ring-1 ring-border"
        >
          {SKETCH_LINES.map((name, line) =>
            lines[line] || same ? (
              <span
                key={name}
                className={cn(
                  'h-1 rounded-full',
                  SKETCH_LINE_WIDTHS[line],
                  lines[line] && (line === 1 ? 'bg-ink-faint' : 'bg-ink-ghost'),
                )}
              />
            ) : null,
          )}
        </span>
      ))}
    </span>
  )
}
