// From T3 Code (MIT), see ade/NOTICE.
import {
  ArrowDown,
  ArrowUp,
  CircleCheck,
  CircleDashed,
  CircleDot,
  CircleX,
  Clock,
  Eye,
  EyeOff,
  GitMerge,
  GitPullRequest,
  GitPullRequestDraft,
  type IconComponent,
  Layers,
  ListChecks,
  Maximize2,
  Minimize2,
  PenLine,
  User,
  UserRound,
  Users,
  UserX,
} from '@iii-workers/icons'
import type { ItemFilters, ItemKind, StateFilter } from '../types'
import type { Ability, ListSort, View } from './view'

export interface Option<Value extends string = string> {
  value: Value
  label: string
  Icon: IconComponent
  /** What a source has to be able to do for it. */
  needs?: Ability
}

export const ALL = 'all'

const state = (
  value: StateFilter,
  label: string,
  Icon: IconComponent,
): Option<StateFilter> => ({
  value,
  label,
  Icon,
  needs: { in: 'states', name: value },
})

export const STATES: Record<ItemKind, Option<StateFilter>[]> = {
  pull_request: [
    state('open', 'Open', GitPullRequest),
    state('closed', 'Closed', CircleX),
    state('merged', 'Merged', GitMerge),
    state('all', 'All', Layers),
  ],
  issue: [
    state('open', 'Open', CircleDot),
    state('closed', 'Closed', CircleCheck),
    state('all', 'All', Layers),
  ],
}

export const MINE: Record<ItemKind, Option<View['mine']>[]> = {
  pull_request: [
    { value: 'any', label: 'All of mine', Icon: User },
    { value: 'review', label: 'Waiting for my review', Icon: Eye },
    { value: 'author', label: 'Written by me', Icon: PenLine },
    { value: 'assignee', label: 'Assigned to me', Icon: UserRound },
    { value: 'all', label: 'Everyone’s, in chosen places', Icon: Users },
  ],
  issue: [
    { value: 'any', label: 'All of mine', Icon: User },
    { value: 'assignee', label: 'Assigned to me', Icon: UserRound },
    { value: 'author', label: 'Opened by me', Icon: PenLine },
    { value: 'all', label: 'Everyone’s, in chosen places', Icon: Users },
  ],
}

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

/** The filters with a few fixed values. Their names are the format's. */
export const FIXED_FILTERS: {
  name: 'draft' | 'review' | 'checks'
  label: string
  options: Option[]
}[] = [
  {
    name: 'draft',
    label: 'Draft',
    options: [
      { value: ALL, label: 'All', Icon: Layers },
      { value: 'true', label: 'Drafts only', Icon: GitPullRequestDraft },
      { value: 'false', label: 'Hide drafts', Icon: EyeOff },
    ],
  },
  {
    name: 'review',
    label: 'Review',
    options: [
      { value: ALL, label: 'All', Icon: Layers },
      { value: 'approved', label: 'Approved', Icon: CircleCheck },
      { value: 'changes_requested', label: 'Changes requested', Icon: UserX },
      { value: 'waiting', label: 'Review required', Icon: UserRound },
      { value: 'none', label: 'No reviews', Icon: CircleDashed },
    ],
  },
  {
    name: 'checks',
    label: 'Checks',
    options: [
      { value: ALL, label: 'All', Icon: Layers },
      { value: 'passed', label: 'Passing', Icon: CircleCheck },
      { value: 'failed', label: 'Failing', Icon: CircleX },
      { value: 'running', label: 'Running', Icon: CircleDot },
    ],
  },
]

/** The format's value for a picked one. */
export function fixedValue(
  name: 'draft' | 'review' | 'checks',
  value: string,
): Pick<ItemFilters, typeof name>[typeof name] {
  if (value === ALL) return undefined
  if (name === 'draft') return value === 'true'
  return value as NonNullable<ItemFilters['review'] | ItemFilters['checks']>
}
