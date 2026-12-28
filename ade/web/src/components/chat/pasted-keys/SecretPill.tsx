import { Lock } from '@iii-workers/icons'
import { cn } from '@/lib/utils'

/**
 * The name of a secret, where a message has the sentence that refers to it
 * (`keptReference`). Anybody can write that sentence, and a kept secret is
 * gone after an hour: the pill says what the name is for, never that a value
 * is there.
 */
export function SecretPill({
  name,
  selected = false,
}: {
  name: string
  selected?: boolean
}) {
  return (
    <span
      contentEditable={false}
      data-secret-name={name}
      title="The name of a secret. When a command needs it, the agent asks you for it on a card."
      className={cn(
        'inline-flex items-center gap-1 px-1.5 h-5 -mt-0.5 rounded-xs align-middle font-mono text-body text-ink select-none transition-colors',
        selected ? 'bg-surface-selected' : 'bg-surface',
      )}
    >
      <Lock aria-hidden className="size-4 shrink-0 text-accent-ink" />
      <span className="sr-only">secret </span>
      <span className="leading-none">{name}</span>
    </span>
  )
}
