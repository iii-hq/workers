import type { Host, PageCommand } from '@iii-dev/console-ui'
import { pageFromModule } from '@iii-dev/console-ui/page-from-module'
import { Columns3, Folder, Milestone, Ticket } from '@iii-workers/icons'
import { KanbanConfigForm } from './src/overlays'
import {
  createKanbanObserverRenderer,
  createPlanRenderer,
  createTicketMentionRenderer,
  createTicketRenderer,
} from './src/renderers'
import {
  BOARD_PAGE_ID,
  COLUMNS_CONFIGURATION_ID,
  PROJECTS_PAGE_ID,
  RELEASES_PAGE_ID,
  TICKET_PAGE_ID,
} from './src/shared'
import { watchNotices } from './src/team/inbox'

export default function setup(host: Host) {
  const page = (title: string, Icon: typeof Columns3, className: string) =>
    pageFromModule<typeof import('./page-body')>(host, 'kanban/page-body.js', {
      title,
      icon: <Icon size={16} />,
      className,
    })
  const Board = page('Kanban', Columns3, 'kb kb-shell kb-hub')
  const Projects = page('Projects', Folder, 'kb kb-shell kb-hub')
  const Releases = page('Releases', Milestone, 'kb kb-shell kb-plan')
  const TicketDetail = page('Ticket', Ticket, 'kb kb-shell')

  host.pages.register({
    id: BOARD_PAGE_ID,
    title: 'Kanban',
    configurationId: COLUMNS_CONFIGURATION_ID,
    resumable: true,
    render: (props) => <Board {...props} entry="board" />,
  })

  host.pages.register({
    id: TICKET_PAGE_ID,
    title: 'Ticket',
    resumable: true,
    render: (props) => <TicketDetail {...props} entry="ticket" />,
  })

  host.pages.register({
    id: RELEASES_PAGE_ID,
    title: 'Releases',
    configurationId: COLUMNS_CONFIGURATION_ID,
    resumable: true,
    render: (props) => <Releases {...props} entry="releases" />,
  })

  host.pages.register({
    id: PROJECTS_PAGE_ID,
    title: 'Projects',
    configurationId: COLUMNS_CONFIGURATION_ID,
    // The same hub as the board, opened on the Overview: projects, their boards and trees are one place.
    resumable: true,
    render: (props) => <Projects {...props} entry="projects" />,
  })

  // Palette rows that work while the page is closed: they open it and hand it the action to start.
  if (host.panels?.open) {
    const open = (pageId: string, action: string) => () => host.panels?.open({ pageId, context: { action } })
    const rows = (pageId: string, noun: string): PageCommand[] => [
      { id: `new-${noun}`, title: `New ${noun}`, run: open(pageId, 'new') },
      {
        id: `convert-${noun}`,
        title: 'Create from a label…',
        keywords: [noun, 'convert'],
        run: open(pageId, 'convert'),
      },
    ]
    host.commands?.register(RELEASES_PAGE_ID, rows(RELEASES_PAGE_ID, 'release'))
    host.commands?.register(PROJECTS_PAGE_ID, rows(PROJECTS_PAGE_ID, 'project'))
  }

  host.configForms.register(COLUMNS_CONFIGURATION_ID, KanbanConfigForm)
  host.functionCalls.register(createTicketRenderer(host))
  host.functionCalls.register(createPlanRenderer(host))
  host.observerRenderers?.register(createKanbanObserverRenderer(host))
  // `@kanban(id="…")` chat mentions preview as the ticket card.
  host.mentions?.registerRenderer(createTicketMentionRenderer(host))
  return watchNotices(host)
}
