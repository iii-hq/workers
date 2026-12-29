import { useSkipPermissionsSetting } from '@/components/chat/SkipPermissionsSwitch'
import { SKIP_TITLE } from '@/lib/skip-permissions'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/**
 * Settings › Chat › "Skip permission prompts" (claude-code-skip-permissions
 * §5), beside the Claude Code accounts row: the global default for the Chat's
 * Claude Code conversations. The switch, its confirmation and its value are
 * the ones the Claude Code provider screen shows (`useSkipPermissionsSetting`).
 * Renders only where D8 holds.
 */
export function SkipPermissionsRow() {
  const setting = useSkipPermissionsSetting()
  if (!setting.visible) return null
  return (
    <SettingsRow
      id={GENERAL_ANCHOR.skipPermissions}
      data-skip-permissions=""
      lang="en"
      label={SKIP_TITLE}
      description={setting.description}
      control={setting.control}
    />
  )
}
