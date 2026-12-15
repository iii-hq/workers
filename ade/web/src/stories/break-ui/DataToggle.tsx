import { Pressable } from '@/components/ui/Pressable'
import { cn } from '@/lib/utils'

/**
 * The break-ui stress harness (Storybook only, never shipped): which dataset
 * a component under test is fed. Every case enters through the same props
 * or fixtures the demo uses; only the data changes.
 */
export const DATA_CASES = [
  { value: 'demo', label: 'Demo data' },
  { value: 'worst', label: 'Worst case' },
  { value: 'empty', label: 'Empty' },
  { value: 'one', label: 'One' },
  { value: 'huge', label: '1,000 rows' },
] as const

export type DataCase = (typeof DATA_CASES)[number]['value']

export const DATA_CASE_VALUES: DataCase[] = DATA_CASES.map((c) => c.value)

/** The Storybook control for `args.data`, so the URL keeps the choice. */
export const DATA_ARG_TYPES = {
  data: {
    control: 'inline-radio',
    options: DATA_CASE_VALUES,
  },
} as const

/**
 * A plain segmented control, fixed at the bottom-centre of the canvas: chrome
 * for the person testing, not part of the design under test. Switching is
 * instant; the story writes the choice to its args (and so the URL).
 */
export function DataToggle({
  value,
  onChange,
  cases = DATA_CASE_VALUES,
}: {
  value: DataCase
  onChange: (next: DataCase) => void
  cases?: readonly DataCase[]
}) {
  return (
    <div
      role="radiogroup"
      aria-label="Dataset"
      className="fixed bottom-4 left-1/2 z-50 flex -translate-x-1/2 gap-0.5 rounded-full bg-muted p-0.5 font-sans text-xs text-muted-foreground shadow-sm"
    >
      {DATA_CASES.filter((c) => cases.includes(c.value)).map((c) => (
        <Pressable
          key={c.value}
          role="radio"
          aria-checked={value === c.value}
          onClick={() => onChange(c.value)}
          className={cn(
            'rounded-full px-3 py-1',
            value === c.value && 'bg-background text-foreground shadow-sm',
          )}
        >
          {c.label}
        </Pressable>
      ))}
    </div>
  )
}
