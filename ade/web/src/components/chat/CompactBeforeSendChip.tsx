import { Minimize2 } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { formatTokens } from '@/lib/autocompact'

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
          <Button
            variant="quiet"
            data-compact-before-send={keep ? 'keep' : 'compact'}
            aria-pressed={!keep}
            aria-label={`Compact ${size} tokens of history before sending`}
            // The caret stays in the message.
            onPointerDown={(event) => event.preventDefault()}
            onClick={onToggle}
            className="px-2 tabular-nums"
          >
            <Minimize2 aria-hidden className="size-4 text-ink-faint" />
            {narrow ? null : (
              <span data-compact-word="">{keep ? 'Keep' : 'Compact'}</span>
            )}
            <span data-compact-size="" className="text-ink-faint">
              {size}
            </span>
          </Button>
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
