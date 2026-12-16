/**
 * Whether this engine shows "Skip permission prompts" (claude-code-skip-
 * permissions §5, D8), and the global switch's value: the harness reports
 * `claude_code` in its chat settings (§1) and the engine has the
 * `claude-code` harness (its row in `harness::harnesses::list`). Short of
 * either, the switch and the project dialog's section hide: an older
 * harness would drop or refuse the setting, and without Claude Code it
 * applies to nothing.
 *
 * The value follows `harness::chat-settings::on-changed` through the chat
 * settings store, so another device's change shows live.
 */
import { useChatSettings } from '@/hooks/use-chat-settings'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { useHarnessCatalog } from '@/lib/harnesses'
import { CLAUDE_CODE_HARNESS_ID } from '@/lib/skip-permissions'

export interface SkipPermissionsApi {
  /** Both halves of D8 hold: the controls show. */
  visible: boolean
  /** The global switch (`claude_code.skip_permissions`), off until read. */
  skipPermissions: boolean
  setSkipPermissions: (on: boolean) => Promise<void>
}

export function useSkipPermissions(enabled = true): SkipPermissionsApi {
  const caps = useChatCapabilities(enabled)
  const chatSettings = useChatSettings(enabled)
  const catalog = useHarnessCatalog(enabled && caps.harnesses)
  const hasClaudeCode = catalog.harnesses.some(
    (entry) => entry.id === CLAUDE_CODE_HARNESS_ID,
  )
  const claudeCode = chatSettings.claudeCode
  return {
    visible: enabled && hasClaudeCode && claudeCode !== null,
    skipPermissions: claudeCode?.skipPermissions ?? false,
    setSkipPermissions: chatSettings.setSkipPermissions,
  }
}
