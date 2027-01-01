import { useMemo } from 'react'
import { useSkipPermissions } from '@/hooks/use-skip-permissions'
import { getDefaultBackend } from '@/lib/backend'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { useTerminalSessions } from '@/lib/terminal-sessions'
import { generalSearchFields } from './general-settings-index'
import type { SettingsSearchField } from './settings-search'

/** The rows of the General page that this engine shows, for a search. */
export function useGeneralSearchFields(
  approvalGateAvailable: boolean,
): SettingsSearchField[] {
  const live = getDefaultBackend().id === 'real'
  // Chat › Projects and Session descriptions render on engines that have them.
  const caps = useChatCapabilities(live)
  const skipPermissions = useSkipPermissions(live).visible
  const terminalSessions = useTerminalSessions().ask !== null
  const { projects, harnesses, harnessRetry: claudeAccounts } = caps
  const descriptions = caps.chatSettings && caps.setDescription
  const autocompact = caps.autocompact && caps.chatSettings
  return useMemo(
    () =>
      generalSearchFields(approvalGateAvailable, {
        projects,
        descriptions,
        claudeAccounts,
        skipPermissions,
        autocompact,
        harnesses,
        terminalSessions,
      }),
    [
      approvalGateAvailable,
      projects,
      descriptions,
      claudeAccounts,
      skipPermissions,
      autocompact,
      harnesses,
      terminalSessions,
    ],
  )
}
