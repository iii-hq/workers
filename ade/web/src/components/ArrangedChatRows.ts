import { type AgentChanges, useAgentChanges } from '@/hooks/use-agent-changes'
import { readAgentRowChanges, showAgentRowChanges } from '@/lib/agent-chat-rows'
import type { AgentRowChange } from '@/lib/sidebar-row-arrange'

const ROWS: AgentChanges<AgentRowChange[]> = {
  doorbell: 'ade::chat-rows::on-changed',
  handler: 'iii::console::chat_rows_changed',
  read: readAgentRowChanges,
  show: showAgentRowChanges,
}

/** Show how an agent arranges the chat rows for a chat this window has open. */
export function ArrangedChatRows(): null {
  useAgentChanges(ROWS)
  return null
}
