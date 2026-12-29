import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import { BoardPage } from './src/board'
import { ReleasesPage } from './src/releases'
import { TicketPage } from './src/ticket'

// The four pages share ticket dialogs, subscriptions and this tab's edits.
export default function KanbanPage({
  entry,
  ...props
}: PageRenderProps & { host: Host; entry: 'board' | 'projects' | 'ticket' | 'releases' }) {
  if (entry === 'ticket') return <TicketPage {...props} />
  if (entry === 'releases') return <ReleasesPage {...props} />
  return <BoardPage {...props} entry={entry} />
}
