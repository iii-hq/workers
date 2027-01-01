import { Copy, Download, FileOutput } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { SideChatToast } from '@/components/chat/side-chats'
import { DropdownMenuSub } from '@/components/shadcn/dropdown-menu'
import {
  ChatMenuItem,
  ChatMenuSubContent,
  ChatMenuSubTrigger,
} from '@/components/ui/ChatMenu'
import {
  type ChatExport,
  dismissExportNotice,
  exportChat,
  useExportNotice,
  useExportRunning,
} from '@/lib/export-chat'
import type { Conversation } from '@/types/chat'

/** Stays open and says so while it runs: a long chat takes a moment to read. */
function ExportItem({
  icon,
  label,
  what,
  conversation,
}: {
  icon: ReactNode
  label: string
  what: ChatExport
  conversation: Conversation
}) {
  const running = useExportRunning(conversation.id, what)
  return (
    <ChatMenuItem
      closeOnClick={false}
      disabled={running}
      onClick={() => void exportChat(what, conversation)}
    >
      {icon}
      {running ? 'Reading the chat…' : label}
    </ChatMenuItem>
  )
}

/** "Export": the whole chat, also what isn't loaded, as Markdown. */
export function ExportMenu({
  conversation,
  hasSubagents,
}: {
  conversation: Conversation
  hasSubagents: boolean
}) {
  return (
    <DropdownMenuSub>
      <ChatMenuSubTrigger>
        <FileOutput aria-hidden />
        Export
      </ChatMenuSubTrigger>
      <ChatMenuSubContent data-row-menu="" className="min-w-52">
        <ExportItem
          icon={<Copy aria-hidden />}
          label="Copy as Markdown"
          what="copy"
          conversation={conversation}
        />
        <ExportItem
          icon={<Download aria-hidden />}
          label="Download as Markdown"
          what="download"
          conversation={conversation}
        />
        {hasSubagents ? (
          <ExportItem
            icon={<Download aria-hidden />}
            label="Download with sub-agents"
            what="download-with-subagents"
            conversation={conversation}
          />
        ) : null}
      </ChatMenuSubContent>
    </DropdownMenuSub>
  )
}

/** How an export ended, also after its menu closed. Once in the app. */
export function ExportToast() {
  return (
    <SideChatToast toast={useExportNotice()} onDismiss={dismissExportNotice} />
  )
}
