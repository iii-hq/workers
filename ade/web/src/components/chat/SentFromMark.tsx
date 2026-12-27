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
 * Which device a message was written on, beside its copy button: shown when
 * the message is pointed at or focused, never on the bubble itself.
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
            className="chat-user-copy chat-user-from flex items-center justify-center"
          />
        }
      >
        <Icon aria-hidden className="size-4" />
      </TooltipTrigger>
      <TooltipContent side="top">{text}</TooltipContent>
    </Tooltip>
  )
}
