import { Minimize2 } from '@iii-workers/icons'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { formatTokens } from '@/lib/autocompact'
import { cn } from '@/lib/utils'

export interface CompactBeforeSend {
  /** What the next message would read again. */
  tokens: number
  /** The person keeps the chat whole for the next message. */
  keep: boolean
  onToggle: () => void
}

/**
 * Beside Send on a long chat its provider no longer has cached: "Compact
 * 216k", and Send compacts first. A click turns it to "Keep".
 */
export function CompactBeforeSendChip({
  tokens,
  keep,
  onToggle,
  narrow = false,
}: CompactBeforeSend & {
  /** No room for the word: the icon and the size. */
  narrow?: boolean
}) {
  const size = formatTokens(tokens)
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Pressable
            data-compact-before-send={keep ? 'keep' : 'compact'}
            aria-pressed={!keep}
            aria-label={`Compact ${size} tokens of history before sending`}
            // The caret stays in the message.
            onPointerDown={(event) => event.preventDefault()}
            onClick={onToggle}
            className={cn(
              'inline-flex h-8 shrink-0 items-center gap-1.5 rounded-lg px-2 text-sm font-medium tabular-nums pointer-coarse:min-h-control-touch',
              'text-ink-faint hover:bg-surface-hover hover:text-ink',
              'aria-pressed:bg-surface-hover aria-pressed:text-ink',
            )}
          >
            <Minimize2 aria-hidden className="size-4 text-ink-faint" />
            {narrow ? null : (
              <span data-compact-word="">{keep ? 'Keep' : 'Compact'}</span>
            )}
            <span data-compact-size="" className="text-ink-faint">
              {size}
            </span>
          </Pressable>
        }
      />
      <TooltipContent side="top">
        {/* One child: the bubble lays its children out in a row. */}
        <div>
          <p>
            {keep
              ? `Your next message keeps all ${size} tokens.`
              : `Your next message compacts ${size} tokens first.`}
          </p>
          <p>
            {keep ? 'Click to compact first' : 'Click to keep the full history'}
          </p>
        </div>
      </TooltipContent>
    </Tooltip>
  )
}
