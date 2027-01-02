import { Settings2, ShieldCheck } from '@iii-workers/icons'
import { useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { LockedModelLabel } from '@/components/ui/LockedModelLabel'
import { Select } from '@/components/ui/Select'
import { SheetOptionList } from '@/components/ui/SheetNavigation'
import type { ModeSays } from '@/lib/backend/acp-options'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import { FullModeConfirmDialog } from './FullModeConfirmDialog'

function modeOptions(says?: ModeSays) {
  return [
    {
      value: 'manual' as const,
      label: 'Manual',
      description: says?.manual ?? 'Asks before each function.',
    },
    {
      value: 'auto' as const,
      label: 'Auto',
      description: says?.auto ?? 'Allowed functions run, the rest ask.',
    },
    {
      value: 'full' as const,
      label: 'Full',
      description: 'Every function runs, no prompts.',
    },
  ]
}

/** Why the mode is shown without a choice; `reason` is approval-gate's own. */
function lockedHint(reason: string): string {
  return `This console may not change the permission mode. ${reason}`
}

interface PermissionModePickerProps {
  /** What a mode means in this chat, where the agent asks otherwise than iii's own. */
  says?: ModeSays
  /** Backend-owned mode for THIS conversation. */
  value: PermissionMode
  /** Sets mode for THIS conversation; selecting full goes through a confirm. */
  onChange: (next: PermissionMode) => void
  /** Disabled while the backend is still loading the initial value. */
  disabled?: boolean
  /** Why this console may not change it, when it may not. */
  lockedReason?: string | null
}

/**
 * In-chat permission mode picker. Lives next to the composer as one compact
 * dropdown and commits each change directly to the backend through `onChange`.
 * Selecting Full gates on the shared confirmation dialog. Allowlist
 * management lives in global Settings, so keep this control narrow.
 */
export function PermissionModePicker({
  value,
  onChange,
  disabled,
  says,
  lockedReason,
}: PermissionModePickerProps) {
  const [pendingFull, setPendingFull] = useState(false)

  if (lockedReason)
    return (
      <LockedModelLabel
        name="approval mode"
        label={
          modeOptions(says).find((mode) => mode.value === value)?.label ?? value
        }
        hint={lockedHint(lockedReason)}
      />
    )

  function handleSelect(next: PermissionMode) {
    if (disabled || next === value) return
    if (next === 'full') {
      setPendingFull(true)
      return
    }
    onChange(next)
  }

  return (
    <>
      {/* One pill like the model and agent beside it: icon, label, chevron,
          quiet until hovered. Auto carries a gear to the allowlist that
          decides what it runs. */}
      <span className="inline-flex min-w-0 shrink-0 items-center">
        <Select<PermissionMode>
          value={value}
          onChange={handleSelect}
          disabled={disabled}
          aria-label="approval mode"
          leading={<ShieldCheck className="size-4" />}
          appearance="pill"
          popupClassName="min-w-64 max-w-80"
          options={modeOptions(says)}
        />
        {value === 'auto' ? (
          <span className="composer-fold-extra inline-flex">
            <IconButton
              label="Configure the Auto mode allowlist"
              disabled={disabled}
              onClick={() =>
                openGeneralSettingsRow([
                  GENERAL_ANCHOR.allowlist,
                  GENERAL_ANCHOR.permissions,
                ])
              }
            >
              <Settings2 aria-hidden className="size-4" />
            </IconButton>
          </span>
        ) : null}
      </span>
      <FullModeConfirmDialog
        open={pendingFull}
        onOpenChange={setPendingFull}
        onConfirm={() => onChange('full')}
        scope="conversation"
      />
    </>
  )
}

interface PermissionModePickerPanelProps {
  says?: ModeSays
  value: PermissionMode
  onChange: (next: PermissionMode) => void
  onRequestFull: () => void
  disabled?: boolean
  lockedReason?: string | null
  className?: string
}

/** Inline permission choices for an existing navigable sheet. */
export function PermissionModePickerPanel({
  value,
  onChange,
  onRequestFull,
  disabled,
  lockedReason,
  className,
  says,
}: PermissionModePickerPanelProps) {
  return (
    <>
      {lockedReason ? (
        <p className="mb-3 px-1 text-sm text-ink-faint">
          {lockedHint(lockedReason)}
        </p>
      ) : null}
      <SheetOptionList
        value={value}
        disabled={disabled || !!lockedReason}
        className={className}
        onChange={(next) => {
          if (next === 'full') onRequestFull()
          else onChange(next)
        }}
        options={modeOptions(says)}
      />
    </>
  )
}
