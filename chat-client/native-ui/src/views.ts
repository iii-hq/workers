/** The views at the top of the list of conversations: what is looked for across all of them. One entry for each. */
import type { Component, IconName, JsonObject } from '@iii-dev/native-ui'
import { DraftsPage } from './pages/drafts'
import { ThreadsPage } from './pages/threads'
import { threads, unreadThreads } from './state'
import { begun, scheduled } from './writing'

export interface View {
  /** Also the name of its page. */
  id: string
  label: string
  icon: IconName
  page: Component<{ params: JsonObject }>
  /** Whether it has a line now. */
  when(): boolean
  /** What is new in it, or waits in it. */
  count(): number
}

/** In the order they are listed. */
export const VIEWS: readonly View[] = [
  {
    id: 'threads',
    label: 'Threads',
    icon: 'message-square',
    page: ThreadsPage,
    when: () => threads().length > 0,
    count: unreadThreads,
  },
  {
    id: 'drafts',
    label: 'Drafts & sent',
    icon: 'send',
    page: DraftsPage,
    when: () => begun().length + scheduled().length > 0,
    count: () => begun().length + scheduled().length,
  },
]

/** Their pages, for the app. */
export const viewPages = Object.fromEntries(VIEWS.map((view) => [view.id, view.page]))
