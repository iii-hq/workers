import { type AgentChanges, useAgentChanges } from '@/hooks/use-agent-changes'
import { readThemePreference, resolveTheme } from '@/hooks/use-theme'
import { showAgentLook } from '@/lib/theme/agent-look'
import { type AgentChange, readInstallation } from '@/lib/theme/installation'

const LOOKS: AgentChanges<AgentChange> = {
  doorbell: 'ade::themes::on-changed',
  handler: 'iii::console::themes_changed',
  read: readInstallation,
  show: (change, hasChat, client) =>
    showAgentLook(change, resolveTheme(readThemePreference()), hasChat, client),
}

/**
 * Keep the browser's themes the installation's, and show what an agent sets
 * for a chat this window has open. An ADE worker that keeps no themes never
 * rings, and the themes stay in this browser.
 */
export function InstalledThemes(): null {
  useAgentChanges(LOOKS)
  return null
}
