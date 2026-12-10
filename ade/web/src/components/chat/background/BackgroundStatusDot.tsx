import { StatusDot } from '@/components/ui/StatusDot'
import {
  type BackgroundItem,
  type ItemTone,
  itemTone,
} from './background-items'

const DOT: Record<
  ItemTone,
  { tone: 'ok' | 'alert' | 'ghost'; pulse?: boolean }
> = {
  // Green only while it runs: the header's online dot, pulsing (acp-agents
  // §4.1, W2-P22). Stopping is muted and still pulses: it is under way.
  live: { tone: 'ok', pulse: true },
  stopping: { tone: 'ghost', pulse: true },
  ended: { tone: 'ghost' },
  alert: { tone: 'alert' },
}

/** A background item's status: live, stopping, how it ended. */
export function BackgroundStatusDot({ item }: { item: BackgroundItem }) {
  const tone = itemTone(item)
  const { tone: dot, pulse } = DOT[tone]
  return <StatusDot tone={dot} pulse={pulse} data-background-tone={tone} />
}
