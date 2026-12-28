import { Monitor, Smartphone } from '@iii-workers/icons'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { Pressable } from '@/components/ui/Pressable'
import { type SentFrom, sentFromText } from '@/lib/sent-from'

const HAND_HELD = ['phone', 'tablet']

/**
 * Which device a message was written on, in the row under its bubble, beside
 * the copy: shown when the message is pointed at or focused.
 */
export function SentFromMark({ from }: { from: SentFrom }) {
  const text = `Sent from ${sentFromText(from)}`
  const Icon = HAND_HELD.includes(from.device?.form ?? '')
    ? Smartphone
    : Monitor
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Pressable
            aria-label={text}
            data-message-action="sent-from"
            className="chat-message-action relative flex size-12 shrink-0 cursor-default items-center justify-center text-ink-ghost hover:text-ink sm:size-5"
          />
        }
      >
        <Icon aria-hidden className="size-4" />
      </TooltipTrigger>
      <TooltipContent side="bottom">{text}</TooltipContent>
    </Tooltip>
  )
}
