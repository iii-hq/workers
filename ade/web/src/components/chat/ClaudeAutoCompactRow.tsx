import { useId, useState } from 'react'
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  CLAUDE_COMPACT_HINT,
  CLAUDE_COMPACT_OPTIONS,
  CLAUDE_COMPACT_TITLE,
  type ClaudeAutoCompact,
} from '@/lib/claude-auto-compact'

/**
 * Settings › Chat › Auto-compact, while the size for all chats is off: where
 * Claude Code compacts its chats. Not there on a harness without it.
 */
export function ClaudeAutoCompactRow({
  value,
  onChange,
}: {
  value: ClaudeAutoCompact | null
  onChange: (value: ClaudeAutoCompact) => Promise<void>
}) {
  const id = useId()
  const [error, setError] = useState<string | null>(null)
  if (!value) return null
  return (
    <section
      className="flex flex-col gap-1.5"
      aria-label={CLAUDE_COMPACT_TITLE}
    >
      <div className="flex flex-wrap items-center gap-3">
        <span id={id} className="flex-1 text-base font-medium text-ink">
          {CLAUDE_COMPACT_TITLE}
        </span>
        <Select
          value={value}
          items={CLAUDE_COMPACT_OPTIONS}
          onValueChange={(next) => {
            const picked = CLAUDE_COMPACT_OPTIONS.find((o) => o.value === next)
            if (!picked) return
            setError(null)
            onChange(picked.value).catch((err: unknown) =>
              setError(
                `Not saved: ${err instanceof Error ? err.message : String(err)}`,
              ),
            )
          }}
        >
          <SelectTrigger aria-labelledby={id} className="w-52">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {CLAUDE_COMPACT_OPTIONS.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <p className="text-body text-ink-faint">{CLAUDE_COMPACT_HINT}</p>
      {error ? (
        <p role="alert" className="text-body text-alert">
          {error}
        </p>
      ) : null}
    </section>
  )
}
