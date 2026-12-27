// From T3 Code (MIT), see ade/NOTICE.
import {
  ArrowDown,
  ArrowUp,
  Clock,
  type IconComponent,
  ListChecks,
  Maximize2,
  Minimize2,
  UserRound,
} from '@iii-workers/icons'
import type { ItemKind } from '../types'
import type { ListSort } from './view'

export interface Option<Value extends string = string> {
  value: Value
  label: string
  Icon: IconComponent
}

export const ALL = 'all'

const UPDATED: Option<ListSort> = {
  value: 'updated',
  label: 'Recently updated',
  Icon: Clock,
}
// An order a service can't give is still made here, among the loaded rows.
const DATES: Option<ListSort>[] = [
  { value: 'newest', label: 'Newest', Icon: ArrowDown },
  { value: 'oldest', label: 'Oldest', Icon: ArrowUp },
]
export const SORTS: Record<ItemKind, Option<ListSort>[]> = {
  pull_request: [
    { value: 'ready', label: 'Ready to merge', Icon: ListChecks },
    { value: 'blocked', label: 'Blocked on me', Icon: UserRound },
    UPDATED,
    ...DATES,
    { value: 'largest', label: 'Largest', Icon: Maximize2 },
    { value: 'smallest', label: 'Smallest', Icon: Minimize2 },
  ],
  issue: [UPDATED, ...DATES],
}
