import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/shadcn/select'
import {
  type FollowUp,
  oppositeBinding,
  saveFollowUp,
  useFollowUp,
} from '@/lib/follow-up'
import { formatBinding, shortcutPlatform } from '@/lib/keybindings/bindings'
import { useSendKey } from '@/lib/send-key'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

const OPTIONS: { value: FollowUp; label: string }[] = [
  { value: 'steer', label: 'Steer' },
  { value: 'queue', label: 'Queue' },
]

/** Chat › Follow-up behavior: what a message does that is sent while the agent works. */
export function FollowUpRow() {
  const followUp = useFollowUp()
  const keys = formatBinding(oppositeBinding(useSendKey()), shortcutPlatform())
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.followUp}
      label="Follow-up behavior"
      description={`${
        followUp === 'steer'
          ? 'While the agent works, your message joins the running turn.'
          : 'While the agent works, your message waits until the turn has ended.'
      } ${keys.join(' + ')} does the opposite for one message.`}
      control={
        <Select
          value={followUp}
          onValueChange={(value) => saveFollowUp(value as FollowUp)}
          items={OPTIONS}
        >
          <SelectTrigger
            aria-label="Follow-up behavior"
            className="h-9 min-w-40 border-border bg-card text-sm hover:bg-surface-hover"
          >
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="end">
            {OPTIONS.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }
    />
  )
}
