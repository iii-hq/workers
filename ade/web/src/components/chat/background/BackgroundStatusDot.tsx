import { StatusDot } from '@/components/ui/StatusDot'
import {
  type BackgroundItem,
  type ItemTone,
  itemTone,
} from './background-items'

const DOT: Record<
  ItemTone,
  { tone: 'accent' | 'warn' | 'ok' | 'alert' | 'ghost'; pulse?: boolean }
> = {
  // Live is the accent, the one glow while it runs (design system).
  live: { tone: 'accent', pulse: true },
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
