import type { SidebarRowLayout } from '@/lib/sidebar-row-layout'
import { conversationThread, rowProject } from '../conversation-thread'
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
  return (
    <div className="conversation-thread" data-depth={0}>
      <SidebarThreadRow
        preview
        thread={conversationThread(conversation, known)}
        variant="card"
        layout={layout}
        project={rowProject(conversation, { projects: PREVIEW_PROJECTS })}
        providerEntryByInstanceId={PROVIDERS}
        isPinned={pinned}
      />
    </div>
  )
}
