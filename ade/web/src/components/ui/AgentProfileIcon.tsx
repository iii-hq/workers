import { AgentSymbol } from '@iii-dev/console-ui/agent-symbol'
import { cn } from '@/lib/utils'

/**
 * A profile keeps the same mark in the menu, in the composer and in the
 * Directory: the shared agent symbol (its `icon` token, or the bundled
 * Deepwork / Workflow marks by id, or the bot), always in ink.
 */
export function AgentProfileIcon({
  id,
  icon,
  compact = false,
}: {
  id?: string
  icon?: string | null
  compact?: boolean
}) {
  return (
    <span
      aria-hidden="true"
      className={cn(
        'inline-flex shrink-0 items-center justify-center',
        compact
          ? 'size-4'
          : 'size-9 rounded-lg border border-border bg-card text-ink',
      )}
    >
      <AgentSymbol
        icon={icon}
        profileId={id}
        size={compact ? 16 : 18}
        strokeWidth={compact ? 1.75 : 1.5}
      />
    </span>
  )
}
