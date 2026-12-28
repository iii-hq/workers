/**
 * The kanban worker's native app for the iii app: the board by state, the
 * list, a ticket with what it asks and its conversation, new tickets,
 * filters, the releases and projects to read, the inbox, and the team one
 * shares a board with. Published by src/native_ui.rs as kanban/native.js; it
 * needs catalogue 7 (Blocks, the Meter a touch filters by, Sentence, the
 * page's keys and leading slot).
 */

import { defineApp } from '@iii-dev/native-ui'
import { FiltersPage } from './pages/filters'
import { InboxPage } from './pages/inbox'
import { NewPage } from './pages/new'
import { PickPage } from './pages/pick'
import { ProjectsPage, ReleasesPage } from './pages/plan'
import { RootPage } from './pages/root'
import { TeamPage } from './pages/team'
import { TextPage } from './pages/text'
import { TicketPage } from './pages/ticket'

defineApp({
  catalog: 7,
  pages: {
    root: RootPage,
    ticket: TicketPage,
    new: { component: NewPage, modal: true },
    text: TextPage,
    pick: PickPage,
    filters: FiltersPage,
    releases: ReleasesPage,
    projects: ProjectsPage,
    inbox: InboxPage,
    team: TeamPage,
  },
})
