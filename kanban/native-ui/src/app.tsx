/**
 * The kanban worker's native app for the iii app: the pulse of every project
 * and of one, the board by state, the list, a ticket with what it asks and
 * its conversation, new tickets and projects, filters, the releases and
 * projects to read, the inbox, and the team one shares a board with; and the
 * six widgets for Home, which are about this machine's board; the one for the
 * Context of a conversation; and what the Chat shows where a ticket was made
 * or moved. Published by src/native_ui.rs as kanban/native.js; it needs
 * catalogue 8 (Ring, Road, Tiles, a Sentence that steps, a Chart that goes on
 * past today), and those last two 10.
 */

import { defineApp } from '@iii-dev/native-ui'
import { ticket } from './message'
import { DayPage } from './pages/day'
import { FiltersPage } from './pages/filters'
import { InboxPage } from './pages/inbox'
import { MilestonePage } from './pages/milestone'
import { NewPage } from './pages/new'
import { NewProjectPage } from './pages/new-project'
import { OwnProjectPage } from './pages/own-project'
import { PickPage } from './pages/pick'
import { ProjectsPage, ReleasesPage } from './pages/plan'
import { RootPage } from './pages/root'
import { TeamPage } from './pages/team'
import { TextPage } from './pages/text'
import { TicketPage } from './pages/ticket'
import { done, far, lands, milestone, project, waits, working } from './widgets'

defineApp({
  catalog: 8,
  pages: {
    root: RootPage,
    ticket: TicketPage,
    project: OwnProjectPage,
    new: { component: NewPage, modal: true },
    'new-project': { component: NewProjectPage, modal: true },
    milestone: { component: MilestonePage, modal: true },
    day: { component: DayPage, modal: true },
    text: TextPage,
    pick: PickPage,
    filters: FiltersPage,
    releases: ReleasesPage,
    projects: ProjectsPage,
    inbox: InboxPage,
    team: TeamPage,
  },
  widgets: { waits, far, lands, milestone, done, working, project },
  messages: [ticket],
})
