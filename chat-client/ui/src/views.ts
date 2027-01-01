/** The views at the top of the list of conversations: what is looked for across all of them. One entry for each. */

import { Bell, Flag, Inbox, MessageSquareText, Send } from '@iii-workers/icons'
import { onlyLooks } from './api'
import { type State, unreadTalks, unreadThreads } from './model'
import type { Side } from './screen'

export interface View {
  id: string
  label: string
  /** What the console's palette calls it. */
  command: string
  icon: typeof MessageSquareText
  /** Where it opens. */
  side: Side
  /** Whether it has a row now, also where there is little room. */
  when(state: State): boolean
  /** What is new in it. A primitive, as `when`: the list draws again only when it changes. */
  count(state: State): number
  /** The count says how many there are, and calls nobody. */
  plain?: boolean
}

/** A machine that was not let in yet knows nothing of what the person keeps for themselves. */
export const isIn = (state: State) => !onlyLooks(state.status)

/** In the order they are listed. */
export const VIEWS: readonly View[] = [
  {
    id: 'unreads',
    label: 'Unreads',
    command: 'Everything unread',
    icon: Inbox,
    side: { is: 'unreads' },
    // Always there: it would come and go all day, and move every row under it each time.
    when: (s) => isIn(s) || unreadTalks(s) > 0,
    count: unreadTalks,
  },
  {
    id: 'threads',
    label: 'Threads',
    command: 'Your threads',
    icon: MessageSquareText,
    side: { is: 'threads' },
    when: (s) => isIn(s) || s.mine.length > 0,
    count: (s) => unreadThreads(s.mine),
  },
  {
    id: 'activity',
    label: 'Activity',
    command: 'Your activity',
    icon: Bell,
    side: { is: 'activity' },
    when: isIn,
    count: (s) => s.activity,
  },
  {
    id: 'later',
    label: 'Later',
    command: 'Saved for later',
    icon: Flag,
    side: { is: 'later' },
    when: isIn,
    count: (s) => s.due,
  },
  {
    id: 'drafts',
    label: 'Drafts and sent',
    command: 'Your drafts and what you sent',
    icon: Send,
    side: { is: 'drafts' },
    when: (s) => s.begun.length + s.scheduled.length > 0,
    count: (s) => s.begun.length + s.scheduled.length,
    plain: true,
  },
]
