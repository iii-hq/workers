import { linkedItems } from '@/lib/linked-items'
import type { SidebarRowLayout } from '@/lib/sidebar-row-layout'
import { conversationThread, rowProject } from '../conversation-thread'
import { linkedItemBadges } from '../LinkedItemBadges'
import { SidebarThreadRow } from '../thread-row/SidebarThreadRow'
import {
  PREVIEW_HARNESSES,
  PREVIEW_PROJECTS,
  type PreviewChat,
} from './preview-conversations'

const PROVIDERS = new Map(
  PREVIEW_HARNESSES.map((harness) => [harness.id, harness]),
)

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
  return (
    <div className="conversation-thread" data-depth={0}>
      <SidebarThreadRow
        preview
        thread={conversationThread(conversation, known)}
        variant="card"
        layout={layout}
        project={rowProject(conversation, { projects: PREVIEW_PROJECTS })}
        providerEntryByInstanceId={PROVIDERS}
        pullRequestBadge={pullRequests}
        issueBadge={issues}
        isPinned={pinned}
      />
    </div>
  )
}
