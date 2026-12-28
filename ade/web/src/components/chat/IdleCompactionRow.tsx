import { useId, useState } from 'react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  IDLE_BEFORE_HINT,
  IDLE_HINT,
  IDLE_OPTIONS,
  IDLE_TITLE,
  type IdleCompaction,
} from '@/lib/idle-compaction'

/**
 * Settings › Chat › Auto-compact: what happens with a long chat its provider
 * no longer has cached (`compaction.idle`). Not there on a harness without it.
 */
export function IdleCompactionRow({
  value,
  onChange,
}: {
  value: IdleCompaction | null
  onChange: (value: IdleCompaction) => Promise<void>
}) {
  const id = useId()
  const [error, setError] = useState<string | null>(null)
  if (!value) return null
  return (
    <section className="flex flex-col gap-1.5" aria-label={IDLE_TITLE}>
      <div className="flex flex-wrap items-center gap-3">
        <span id={id} className="flex-1 text-sm font-medium text-ink">
          {IDLE_TITLE}
        </span>
        <Select
          value={value}
          items={IDLE_OPTIONS}
          onValueChange={(next) => {
            const picked = IDLE_OPTIONS.find((option) => option.value === next)
            if (!picked) return
            setError(null)
            onChange(picked.value).catch((err: unknown) =>
              setError(
                `Not saved: ${err instanceof Error ? err.message : String(err)}`,
              ),
            )
          }}
        >
          <SelectTrigger aria-labelledby={id} className="w-56">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {IDLE_OPTIONS.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <p className="text-xs text-ink-faint">{IDLE_HINT}</p>
      {value === 'before_cache_expires' ? (
        <p className="text-xs text-ink-faint">{IDLE_BEFORE_HINT}</p>
      ) : null}
      {error ? (
        <p role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </section>
  )
}
