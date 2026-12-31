/** The views at the top of the list of conversations: what is looked for across all of them. One entry for each. */
import type { Component, IconName, JsonObject } from '@iii-dev/native-ui'
import { ActivityPage } from './pages/activity'
import { LaterPage } from './pages/later'
import { ThreadsPage } from './pages/threads'
import { UnreadsPage } from './pages/unreads'
import { activity, due, outside, threads, unreadTalks, unreadThreads } from './state'

export interface View {
  /** Also the name of its page. */
  id: string
  label: string
  icon: IconName
  page: Component<{ params: JsonObject }>
  /** Whether it has a line now. */
  when(): boolean
  /** What is new in it. */
  count(): number
}

/** A machine that was not let in yet knows nothing of what the person keeps for themselves. */
const isIn = () => !outside()

/** In the order they are listed. */
export const VIEWS: readonly View[] = [
  {
    id: 'unreads',
    label: 'Unreads',
    icon: 'inbox',
    page: UnreadsPage,
    when: () => unreadTalks() > 0,
    count: unreadTalks,
  },
  {
    id: 'threads',
    label: 'Threads',
    icon: 'message-square',
    page: ThreadsPage,
    when: () => isIn() || threads().length > 0,
    count: unreadThreads,
  },
  {
    id: 'activity',
    label: 'Activity',
    icon: 'bell',
    page: ActivityPage,
    when: isIn,
    count: activity,
  },
  {
    id: 'later',
    label: 'Later',
    icon: 'flag',
    page: LaterPage,
    when: isIn,
    count: due,
  },
]

/** Their pages, for the app. */
export const viewPages = Object.fromEntries(VIEWS.map((view) => [view.id, view.page]))
