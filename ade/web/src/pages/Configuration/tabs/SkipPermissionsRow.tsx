import { useState } from 'react'
import { SkipFlagText } from '@/components/chat/SkipFlagText'
import { Switch } from '@/components/shadcn/switch'
import { useConfirm } from '@/components/ui/ConfirmDialog'
import { useSkipPermissions } from '@/hooks/use-skip-permissions'
import { getDefaultBackend } from '@/lib/backend'
import { errText } from '@/lib/errors'
import {
  CONFIRM_CANCEL,
  CONFIRM_SKIP,
  CONFIRM_TITLE,
  confirmBody,
  SKIP_SUBTITLE,
  SKIP_TITLE,
} from '@/lib/skip-permissions'
import { SettingsRow } from '../components/primitives'
import { GENERAL_ANCHOR } from '../lib/general-settings-index'

/**
 * Settings › Chat › "Skip permission prompts" (claude-code-skip-permissions
 * §5), beside the Claude Code accounts row: the global default for the Chat's
 * Claude Code conversations (`harness::chat-settings` `claude_code`, §1).
 * Turning it on asks first; turning it off applies at once. It follows
 * `harness::chat-settings::on-changed`, so another device's change shows
 * live. Renders only where D8 holds (`useSkipPermissions`).
 */
export function SkipPermissionsRow() {
  const skip = useSkipPermissions(getDefaultBackend().id === 'real')
  const { confirm, dialog } = useConfirm()
  const [error, setError] = useState<string | null>(null)
  if (!skip.visible) return null

  const apply = (on: boolean) => {
    setError(null)
    void skip
      .setSkipPermissions(on)
      .catch((err: unknown) => setError(`Not saved: ${errText(err)}`))
  }

  return (
    <SettingsRow
      id={GENERAL_ANCHOR.skipPermissions}
      data-skip-permissions=""
      label={SKIP_TITLE}
      description={error ?? <SkipFlagText text={SKIP_SUBTITLE} />}
      control={
        <>
          <Switch
            aria-label={SKIP_TITLE}
            checked={skip.skipPermissions}
            onCheckedChange={(checked) => {
              if (!checked) {
                apply(false)
                return
              }
              void confirm({
                title: CONFIRM_TITLE,
                description: confirmBody('global'),
                confirmLabel: CONFIRM_SKIP,
                cancelLabel: CONFIRM_CANCEL,
                tone: 'danger',
              }).then((yes) => {
                if (yes) apply(true)
              })
            }}
          />
          {dialog}
        </>
      }
    />
  )
}
