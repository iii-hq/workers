import { Settings2, ShieldQuestion } from '@iii-workers/icons'
import { useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import { Select } from '@/components/ui/Select'
import { SheetOptionList } from '@/components/ui/SheetNavigation'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import { FullModeConfirmDialog } from './FullModeConfirmDialog'
import { PERMISSION_MODE_ICONS } from './PermissionButton'

interface PermissionModePickerProps {
  /** Backend-owned mode for THIS conversation. */
  value: PermissionMode
  /** Sets mode for THIS conversation; selecting full goes through a confirm. */
  onChange: (next: PermissionMode) => void
  disabled?: boolean
  /** `value` is not known yet: disabled, and no mode's icon. */
  loading?: boolean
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
  disabled: locked,
  loading = false,
}: PermissionModePickerProps) {
  const disabled = locked || loading
  const [pendingFull, setPendingFull] = useState(false)
  // Alone in a narrow composer, it has to tell the modes apart.
  const ModeIcon = loading ? ShieldQuestion : PERMISSION_MODE_ICONS[value]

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
      <span
        className="inline-flex min-w-0 shrink-0 items-center"
        // Manual is its icon alone.
        title={`Permissions: ${loading ? 'loading' : `${value[0].toUpperCase()}${value.slice(1)}`}`}
      >
        <Select<PermissionMode>
          value={value}
          onChange={handleSelect}
          disabled={disabled}
          aria-label="approval mode"
          leading={<ModeIcon className="size-4" />}
          appearance="pill"
          popupClassName="min-w-64"
          options={[
            {
              value: 'manual',
              label: 'Manual',
              description: 'Asks before each function.',
            },
            {
              value: 'auto',
              label: 'Auto',
              description: 'Allowed functions run, the rest ask.',
            },
            {
              value: 'full',
              label: 'Full',
              description: 'Every function runs, no prompts.',
            },
          ]}
        />
        {value === 'auto' ? (
          <span className="composer-fold-extra inline-flex">
            <IconButton
              label="Configure the Auto mode allowlist"
              data-auto-allowlist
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
  /** `null`: not known yet, so none is shown as chosen. */
  value: PermissionMode | null
  onChange: (next: PermissionMode) => void
  /** A tap on the mode that holds already. */
  onReselect?: () => void
  onRequestFull: () => void
  disabled?: boolean
  className?: string
}

/** Inline permission choices for an existing navigable sheet. */
export function PermissionModePickerPanel({
  value,
  onChange,
  onReselect,
  onRequestFull,
  disabled,
  className,
}: PermissionModePickerPanelProps) {
  return (
    <SheetOptionList
      value={value}
      disabled={disabled}
      className={className}
      onReselect={onReselect}
      onChange={(next) => {
        if (next === 'full') onRequestFull()
        else onChange(next)
      }}
      options={[
        {
          value: 'manual',
          label: 'Manual',
          description: 'Asks before each function.',
        },
        {
          value: 'auto',
          label: 'Auto',
          description: 'Allowed functions run, the rest ask.',
        },
        {
          value: 'full',
          label: 'Full',
          description: 'Every function runs, no prompts.',
        },
      ]}
    />
  )
}
