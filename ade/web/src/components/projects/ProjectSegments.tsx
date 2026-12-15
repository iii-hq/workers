import type { Ref } from 'react'
import { cn } from '@/lib/utils'

export interface ProjectSegment<T extends string> {
  value: T
  label: string
}

/**
 * The project dialog's segmented choice (Auto-compact, Permission prompts):
 * one row of equal segments on a muted track, the checked one raised.
 *
 * Each segment is a label around a visually hidden native radio sharing one
 * `name`, so assistive tech reads a group of exactly as many choices and
 * arrow keys move between them; no radio circle is drawn. The caller wraps
 * it in a `fieldset` with its `legend`.
 */
export function ProjectSegments<T extends string>({
  name,
  idPrefix,
  segments,
  value,
  onChange,
  choiceRef,
  wrap = false,
}: {
  /** The radios' shared `name`. */
  name: string
  /** Each radio's id is `${idPrefix}-${value}`. */
  idPrefix: string
  segments: readonly ProjectSegment<T>[]
  value: T
  onChange: (next: T) => void
  /** The checked radio, for the dialog opened on this section. */
  choiceRef?: Ref<HTMLInputElement>
  /**
   * A label too long for its segment wraps onto a second line (the row
   * grows) instead of being cut: "Default (Skip)" in a phone-wide dialog.
   */
  wrap?: boolean
}) {
  return (
    <div className="grid auto-cols-fr grid-flow-col gap-0.5 rounded-lg bg-muted p-0.5">
      {segments.map((segment) => {
        const checked = value === segment.value
        return (
          <label
            key={segment.value}
            data-checked={checked || undefined}
            className={cn(
              'relative flex cursor-pointer items-center justify-center rounded-md px-2 text-center text-body font-medium text-ink-faint transition-colors duration-(--motion-duration-control) hover:text-ink has-focus-visible:ring-3 has-focus-visible:ring-ring/50 data-checked:bg-background dark:data-checked:bg-input/30 data-checked:text-ink data-checked:shadow-xs data-checked:ring-1 data-checked:ring-border',
              wrap
                ? 'min-h-8 py-1 pointer-coarse:min-h-11'
                : 'h-8 pointer-coarse:h-11',
            )}
          >
            <input
              ref={checked ? choiceRef : undefined}
              type="radio"
              id={`${idPrefix}-${segment.value}`}
              name={name}
              value={segment.value}
              checked={checked}
              onChange={() => onChange(segment.value)}
              className="sr-only"
            />
            <span className={wrap ? 'leading-tight' : 'truncate'}>
              {segment.label}
            </span>
          </label>
        )
      })}
    </div>
  )
}
