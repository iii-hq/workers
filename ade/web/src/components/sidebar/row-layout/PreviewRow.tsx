import { linkedItems } from '@/lib/linked-items'
import type { SidebarRowLayout } from '@/lib/sidebar-row-layout'
import { conversationThread, rowProject } from '../conversation-thread'
import { linkedItemBadges } from '../LinkedItemBadges'
import { SidebarThreadRow } from '../thread-row/SidebarThreadRow'
import { sidebarRowContent } from '../thread-row/sidebarRowContent'
import { cardLayout } from '../thread-row/sidebarRowLines'
import {
  PREVIEW_HARNESSES,
  PREVIEW_PROJECTS,
  type PreviewChat,
} from './preview-conversations'

const PROVIDERS = new Map(
  PREVIEW_HARNESSES.map((harness) => [harness.id, harness]),
)

/** Named on a card that names no project and no harness. */
const SAMPLE_MODEL = 'Opus 5.6'

/** A sample chat as the list draws a real one. */
export function PreviewRow({
  chat,
  layout,
}: {
  chat: PreviewChat
  layout: SidebarRowLayout
}) {
  const { conversation, pinned, ...known } = chat
  const { pullRequests, issues } = linkedItemBadges(
    linkedItems(conversation),
    true,
  )
  const row = {
    thread: conversationThread(conversation, known),
    project: rowProject(conversation, { projects: PREVIEW_PROJECTS }),
    providerEntryByInstanceId: PROVIDERS,
    pullRequestBadge: pullRequests,
    issueBadge: issues,
  }
  const content = sidebarRowContent(row)
  const own = cardLayout(layout, content)
  return (
    <div className="conversation-thread" data-depth={0}>
      <SidebarThreadRow
        preview
        {...row}
        variant="card"
        modelLabel={SAMPLE_MODEL}
        layout={own}
        isPinned={pinned}
      />
    </div>
  )
}
