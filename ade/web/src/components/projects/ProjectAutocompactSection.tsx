import { type Ref, useId } from 'react'
import { AutocompactTokenInput } from '@/components/chat/AutocompactTokenInput'
import {
  AUTOCOMPACT_PRESETS,
  fieldTokens,
  formatTokens,
  type GlobalAutocompact,
  globalNow,
  SECTION_LABEL,
  VALUE_LEAD,
  VALUE_TRAIL,
} from '@/lib/autocompact'
import { cn } from '@/lib/utils'

/** The section's three choices (§3.3.2). */
export type ProjectAutocompactMode = 'inherit' | 'tokens' | 'off'

/** What each segment says, short enough to share one row. */
const SEGMENTS: { value: ProjectAutocompactMode; label: string }[] = [
  { value: 'inherit', label: 'Global setting' },
  { value: 'tokens', label: 'Custom size' },
  { value: 'off', label: "Model's limit" },
]

/**
 * The project dialog's "Auto-compact" (§3.3.2), as one segmented control:
 * use the global setting, compact at a size (a field and the preset sizes
 * show under the control), or only at the model's limit. The dialog keeps
 * the draft and sends it with `harness::projects::create|update`.
 *
 * Each segment is a label around a visually hidden native radio sharing one
 * `name`, so assistive tech reads a group of exactly three and arrow keys
 * move between them; no radio circle is drawn.
 */
export function ProjectAutocompactSection({
  mode,
  text,
  onModeChange,
  onTextChange,
  global,
  stored,
  error,
  choiceRef,
  fieldRef,
}: {
  mode: ProjectAutocompactMode
  /** The size field's text: `160k`, `400000`, `1.2M`. */
  text: string
  onModeChange: (next: ProjectAutocompactMode) => void
  onTextChange: (next: string) => void
  /**
   * The global setting, for "Now at 400k"; undefined while it isn't read
   * (no value shown, never a guess).
   */
  global: GlobalAutocompact | undefined
  /** The exact size the field was seeded with (`fieldTokens`). */
  stored?: number
  error?: string
  /** The checked choice, for the dialog opened on this section. */
  choiceRef?: Ref<HTMLInputElement>
  fieldRef?: Ref<HTMLInputElement>
}) {
  const ids = useId()
  const name = `${ids}-mode`
  const parsed = fieldTokens(text, stored)
  const typed = parsed.ok ? parsed.tokens : null
  return (
    <fieldset
      data-project-autocompact=""
      aria-describedby={`${ids}-hint`}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">
        {SECTION_LABEL}
      </legend>
      <div className="grid grid-cols-3 gap-0.5 rounded-lg bg-muted p-0.5">
        {SEGMENTS.map((segment) => {
          const checked = mode === segment.value
          return (
            <label
              key={segment.value}
              data-checked={checked || undefined}
              className="relative flex h-8 cursor-pointer items-center justify-center rounded-md px-2 text-center text-[13px] font-medium text-ink-faint transition-colors duration-[var(--motion-duration-control)] hover:text-ink has-focus-visible:ring-3 has-focus-visible:ring-ring/50 data-checked:bg-background data-checked:text-ink data-checked:shadow-xs data-checked:ring-1 data-checked:ring-border pointer-coarse:h-11"
            >
              <input
                ref={checked ? choiceRef : undefined}
                type="radio"
                id={`${ids}-${segment.value}`}
                name={name}
                value={segment.value}
                checked={checked}
                onChange={() => onModeChange(segment.value)}
                className="sr-only"
              />
              <span className="truncate">{segment.label}</span>
            </label>
          )
        })}
      </div>
      {mode === 'tokens' ? (
        <div className="flex flex-col gap-2 pt-1">
          <div className="flex items-center gap-2 text-sm text-ink">
            <AutocompactTokenInput
              ref={fieldRef}
              aria-label={`${VALUE_LEAD} (${VALUE_TRAIL})`}
              name="project-autocompact-tokens"
              value={text}
              onChange={onTextChange}
              invalid={Boolean(error)}
              aria-describedby={error ? `${ids}-error` : `${ids}-hint`}
              className="h-8"
            />
            <span className="text-ink-faint">{VALUE_TRAIL}</span>
          </div>
          <fieldset
            aria-label="Sizes"
            className="flex flex-wrap items-center gap-1.5"
          >
            {AUTOCOMPACT_PRESETS.map((preset) => {
              const selected = typed === preset
              return (
                <button
                  key={preset}
                  type="button"
                  data-autocompact-preset={preset}
                  aria-pressed={selected}
                  onClick={() => onTextChange(formatTokens(preset))}
                  className={cn(
                    'inline-flex h-7 items-center rounded-md px-2.5 text-xs font-medium tabular-nums focus-visible:ring-3 focus-visible:outline-none focus-visible:ring-ring/50 pointer-coarse:h-11',
                    selected
                      ? 'bg-secondary text-ink ring-1 ring-ink-faint/40'
                      : 'text-ink-faint ring-1 ring-border hover:bg-muted hover:text-ink',
                  )}
                >
                  {formatTokens(preset)}
                </button>
              )
            })}
          </fieldset>
        </div>
      ) : null}
      {error ? (
        <p id={`${ids}-error`} role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
      <p id={`${ids}-hint`} className="text-xs leading-5 text-ink-faint">
        {mode === 'inherit'
          ? global
            ? `Follows the global setting, now ${globalNow(global)}.`
            : 'Follows the global setting.'
          : mode === 'tokens'
            ? 'Compacts at this size, or at the model’s own limit if that comes first.'
            : 'Compacts only when the model reaches its own limit.'}
      </p>
    </fieldset>
  )
}
