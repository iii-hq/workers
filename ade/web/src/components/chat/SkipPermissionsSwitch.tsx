import { type ReactNode, useId, useRef, useState } from 'react'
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
import { SkipFlagText } from './SkipFlagText'

export interface SkipPermissionsSetting {
  /** D8 holds: the switch shows. */
  visible: boolean
  /** The subtitle, or why the last change wasn't saved. */
  description: ReactNode
  /** The switch, with its confirmation. */
  control: ReactNode
}

/** Why a change wasn't saved, and the value shown once it was rolled back. */
interface Refusal {
  message: string
  shown: boolean
}

/**
 * "Skip permission prompts" (claude-code-skip-permissions §5): the global
 * switch (`harness::chat-settings` `claude_code.skip_permissions`, §1), one
 * behaviour wherever it shows (Settings › Chat under the Claude Code
 * accounts, and the Claude Code provider's own screen). Turning it on asks
 * first; turning it off applies at once. The value is the chat settings
 * store's, so it follows `harness::chat-settings::on-changed` and the two
 * places never disagree.
 *
 * Only the latest change speaks: an earlier one that ends after it neither
 * clears nor shows a refusal. A refusal stays until the value moves on (a
 * later change saved here or on another device).
 */
export function useSkipPermissionsSetting(): SkipPermissionsSetting {
  const skip = useSkipPermissions(getDefaultBackend().id === 'real')
  const { confirm, dialog } = useConfirm()
  const [refusal, setRefusal] = useState<Refusal | null>(null)
  const latest = useRef(0)
  const checked = skip.skipPermissions

  const apply = (on: boolean) => {
    const seq = ++latest.current
    setRefusal(null)
    skip.setSkipPermissions(on).then(
      () => {
        if (seq === latest.current) setRefusal(null)
      },
      (err: unknown) => {
        if (seq !== latest.current) return
        setRefusal({ message: `Not saved: ${errText(err)}`, shown: !on })
      },
    )
  }

  const shownRefusal =
    refusal && refusal.shown === checked ? refusal.message : null

  return {
    visible: skip.visible,
    description: shownRefusal ?? <SkipFlagText text={SKIP_SUBTITLE} />,
    control: (
      <>
        <Switch
          aria-label={SKIP_TITLE}
          checked={checked}
          onCheckedChange={(next) => {
            if (!next) {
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
    ),
  }
}

/**
 * The switch on the Claude Code provider's own screen (the model picker's
 * Claude Code page), beside its accounts. It follows D8 alone, so it shows
 * even where the accounts section doesn't (no tmux, or an older one).
 */
export function ClaudeCodeSkipPermissionsSection() {
  const setting = useSkipPermissionsSetting()
  const id = useId()
  if (!setting.visible) return null
  // The card of the provider's own settings (ProviderSettingsForm).
  return (
    <section
      aria-labelledby={`${id}-title`}
      data-claude-code-skip-permissions=""
      className="pt-2 pb-5"
    >
      <div className="flex items-center justify-between gap-4 rounded-xl bg-surface px-5 py-4 ring-1 ring-inset ring-edge">
        <div className="min-w-0 flex-1 space-y-0.5">
          <h3 id={`${id}-title`} className="text-sm font-medium text-ink">
            {SKIP_TITLE}
          </h3>
          <p className="text-body leading-relaxed text-ink-faint [overflow-wrap:anywhere]">
            {setting.description}
          </p>
        </div>
        <div className="shrink-0">{setting.control}</div>
      </div>
    </section>
  )
}
