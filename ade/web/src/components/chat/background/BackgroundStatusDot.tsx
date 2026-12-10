import { StatusDot } from '@/components/ui/StatusDot'
import {
  type BackgroundItem,
  type ItemTone,
  itemTone,
} from './background-items'

const DOT: Record<
  ItemTone,
  { tone: 'warn' | 'ok' | 'alert' | 'ghost'; pulse?: boolean }
> = {
  // Live is the green of the header's online dot, pulsing while it runs
  // (acp-agents §4.1: "the green live dot").
  live: { tone: 'ok', pulse: true },
  stopping: { tone: 'warn', pulse: true },
  ok: { tone: 'ok' },
  alert: { tone: 'alert' },
  ended: { tone: 'ghost' },
  lost: { tone: 'warn' },
}

/** A background item's status: live, stopping, how it ended. */
export function BackgroundStatusDot({ item }: { item: BackgroundItem }) {
  const tone = itemTone(item)
  const { tone: dot, pulse } = DOT[tone]
  return <StatusDot tone={dot} pulse={pulse} data-background-tone={tone} />
}
