/** The views at the top of the list of conversations: what is looked for across all of them. One entry for each. */
import type { Component, IconName, JsonObject } from '@iii-dev/native-ui'
import { newIcon } from './drawn'
import { ActivityPage } from './pages/activity'
import { DraftsPage } from './pages/drafts'
import { LaterPage } from './pages/later'
import { ThreadsPage } from './pages/threads'
import { UnreadsPage } from './pages/unreads'
import { isWide } from './parts'
import { activity, due, outside, threads, unreadTalks, unreadThreads } from './state'
import { begun, scheduled } from './writing'

export interface View {
  /** Also the name of its page. */
  id: string
  label: string
  icon(): IconName
  page: Component<{ params: JsonObject }>
  /** Whether it has a line now. */
  when(): boolean
  /** What is new in it, or waits in it. */
  count(): number
  /** What that is, for who hears it. */
  counts: string
}

/** A machine that was not let in yet knows nothing of what the person keeps for themselves. */
const isIn = () => !outside()

/** In the order they are listed. */
export const VIEWS: readonly View[] = [
  {
    id: 'unreads',
    label: 'Unreads',
    icon: () => 'inbox',
    page: UnreadsPage,
    when: () => isIn() || unreadTalks() > 0,
    count: unreadTalks,
    counts: 'new',
  },
  {
    id: 'threads',
    label: 'Threads',
    icon: () => newIcon('message-square-text', 'message-square'),
    page: ThreadsPage,
    when: () => isIn() || threads().length > 0,
    count: unreadThreads,
    counts: 'new',
  },
  {
    id: 'activity',
    label: 'Activity',
    icon: () => 'bell',
    page: ActivityPage,
    when: isIn,
    count: activity,
    counts: 'new',
  },
  {
    id: 'later',
    label: 'Later',
    icon: () => 'flag',
    page: LaterPage,
    when: isIn,
    count: due,
    counts: 'due',
  },
  {
    id: 'drafts',
    label: 'Drafts and sent',
    icon: () => 'send',
    page: DraftsPage,
    // A phone has less room: there it stands only while something is in it.
    when: () => (isWide() && isIn()) || begun().length + scheduled().length > 0,
    count: () => begun().length + scheduled().length,
    counts: 'begun',
  },
]

/** Their pages, for the app. */
export const viewPages = Object.fromEntries(VIEWS.map((view) => [view.id, view.page]))
