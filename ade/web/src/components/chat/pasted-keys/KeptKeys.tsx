import { KeyRound, X } from '@iii-workers/icons'
import { IconButton } from '@/components/ui/IconButton'
import { type KeyChip, removePastedKey } from '@/lib/pasted-keys/store'

export function KeptKeys({
  sessionId,
  items,
}: {
  sessionId: string
  items: readonly KeyChip[]
}) {
  return (
    <div className="flex flex-col gap-1 border-b border-border px-3 py-2 font-inter text-body">
      {items.map(({ id, name }) => (
        <div
          key={id}
          data-kept-key={id}
          className="flex min-w-0 items-center gap-1.5"
        >
          <KeyRound aria-hidden className="size-4 shrink-0 text-ink-faint" />
          <span className="min-w-0 flex-1 truncate" title={name}>
            {name}
          </span>
          <span className="text-ink-faint">Kept out of the chat</span>
          <IconButton
            label={`Remove ${name}`}
            size="sm"
            onClick={() => removePastedKey(sessionId, id)}
          >
            <X aria-hidden className="size-4" />
          </IconButton>
        </div>
      ))}
    </div>
  )
}
