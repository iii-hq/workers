import { useId, useState } from 'react'
import { Switch } from '@/components/shadcn/switch'
import {
  BACKGROUND_HINT,
  BACKGROUND_LABEL,
  type BackgroundSummary,
} from '@/lib/background-summary'

/**
 * Settings › Chat › Auto-compact: the summary is written beside the turn and
 * swapped in when it is due (`compaction.background`). Not there on a harness
 * that doesn't have it.
 */
export function BackgroundSummaryRow({
  setting,
  onChange,
}: {
  setting: BackgroundSummary | null
  onChange: (on: boolean) => Promise<void>
}) {
  const id = useId()
  const [error, setError] = useState<string | null>(null)
  if (!setting) return null
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center gap-3">
        <label htmlFor={id} className="flex-1 text-sm font-medium text-ink">
          {BACKGROUND_LABEL}
        </label>
        <Switch
          id={id}
          aria-label={BACKGROUND_LABEL}
          aria-describedby={`${id}-hint`}
          checked={setting.on}
          onCheckedChange={(checked) => {
            setError(null)
            onChange(checked === true).catch((err: unknown) =>
              setError(
                `Not saved: ${err instanceof Error ? err.message : String(err)}`,
              ),
            )
          }}
        />
      </div>
      <p id={`${id}-hint`} className="text-xs text-ink-faint">
        {BACKGROUND_HINT}
      </p>
      {error ? (
        <p role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </div>
  )
}
