import {
  Ban,
  CircleAlert,
  Clock,
  Gauge,
  Hourglass,
  KeyRound,
  type LucideIcon,
  ServerCrash,
  Settings2,
  Unplug,
  UserX,
  Wallet,
} from '@iii-workers/icons'
import type { TurnFailureCategory } from '@/lib/turn-failure'

/** What kind of trouble it was, at a glance: on the card and on the quiet row. */
export const FAILURE_ICON: Record<TurnFailureCategory, LucideIcon> = {
  auth: KeyRound,
  'usage-limit': Hourglass,
  account: UserX,
  billing: Wallet,
  configuration: Settings2,
  context: Gauge,
  'rate-limit': Hourglass,
  connection: Unplug,
  rejected: Ban,
  send: Unplug,
  preparing: Clock,
  internal: ServerCrash,
  unknown: CircleAlert,
}
