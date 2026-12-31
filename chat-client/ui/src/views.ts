/** The views at the top of the list of conversations: what is looked for across all of them. One entry for each. */

import { MessageSquareText, Send } from '@iii-workers/icons'
import { type State, unreadThreads } from './model'
import type { Side } from './screen'

export interface View {
  id: string
  label: string
  /** What the console's palette calls it. */
  command: string
  icon: typeof MessageSquareText
  /** Where it opens. */
  side: Side
  /** Whether it has a row now. */
  when(state: State): boolean
  /** What is new in it. A primitive, as `when`: the list draws again only when it changes. */
  count(state: State): number
  /** How many there are, when nothing of it is new: a number that asks for nothing. */
  total?(state: State): number
}

/** In the order they are listed. */
export const VIEWS: readonly View[] = [
  {
    id: 'threads',
    label: 'Threads',
    command: 'Your threads',
    icon: MessageSquareText,
    side: { is: 'threads' },
    when: (s) => s.mine.length > 0,
    count: (s) => unreadThreads(s.mine),
  },
  {
    id: 'drafts',
    label: 'Drafts & sent',
    command: 'Your drafts and what you sent',
    icon: Send,
    side: { is: 'drafts' },
    when: (s) => s.begun.length + s.scheduled.length > 0,
    count: () => 0,
    total: (s) => s.begun.length + s.scheduled.length,
  },
]
