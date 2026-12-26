import type { SidebarRowLayout } from '@/lib/sidebar-row-layout'
import { conversationThread, rowProject } from '../conversation-thread'
import { SidebarThreadRow } from '../thread-row/SidebarThreadRow'
import { sidebarRowContent } from '../thread-row/sidebarRowContent'
import { cardLayout, cardVariant } from '../thread-row/sidebarRowLines'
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
  const row = {
    thread: conversationThread(conversation, known),
    project: rowProject(conversation, { projects: PREVIEW_PROJECTS }),
    providerEntryByInstanceId: PROVIDERS,
  }
  const content = sidebarRowContent(row)
  const own = cardLayout(layout, content)
  return (
    <div className="conversation-thread" data-depth={0}>
      <SidebarThreadRow
        preview
        {...row}
        variant={cardVariant(own, content)}
        layout={own}
        isPinned={pinned}
      />
    </div>
  )
}
