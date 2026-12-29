import type { Host, PageRenderProps } from '@iii-dev/console-ui'
import { useState } from 'react'
import { BoardPage } from './src/board'
import { PlanDrafts } from './src/plan-dialogs'
import { ReleasesPage } from './src/releases'
import { TicketPage } from './src/ticket'

// The four pages share ticket dialogs, subscriptions and this tab's edits.
export default function KanbanPage({
  entry,
  ...props
}: PageRenderProps & { host: Host; entry: 'board' | 'projects' | 'ticket' | 'releases' }) {
  const [drafts] = useState(() => new Map<string, string>())
  if (entry === 'ticket') return <TicketPage {...props} />
  return (
    <PlanDrafts value={drafts}>
      {entry === 'releases' ? <ReleasesPage {...props} /> : <BoardPage {...props} entry={entry} />}
    </PlanDrafts>
  )
}
