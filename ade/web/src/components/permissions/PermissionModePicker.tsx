import {
  ChevronDown,
  Folder,
  ListChecks,
  Settings2,
  ShieldCheck,
} from '@iii-workers/icons'
import { useState } from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { IconButton } from '@/components/ui/IconButton'
import {
  SheetMenuGroup,
  SheetMenuRow,
  SheetOptionList,
} from '@/components/ui/SheetNavigation'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'
import { FullModeConfirmDialog } from './FullModeConfirmDialog'
import { usePermissionScreens } from './permission-screens'

const MODES: readonly {
  value: PermissionMode
  label: string
  description: string
}[] = [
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
]

/** Opens the list of functions that Auto mode runs in new conversations. */
export function openAllowlistSettings() {
  openGeneralSettingsRow([GENERAL_ANCHOR.allowlist, GENERAL_ANCHOR.permissions])
}

interface PermissionModePickerProps {
  /** Backend-owned mode for THIS conversation. */
  value: PermissionMode
  /** Sets mode for THIS conversation; selecting full goes through a confirm. */
  onChange: (next: PermissionMode) => void
  /** Disabled while the backend is still loading the initial value. */
  disabled?: boolean
}

/**
 * In-chat permission mode picker. Lives next to the composer as one compact
 * menu and commits each change directly to the backend through `onChange`.
 * Selecting Full gates on the shared confirmation dialog. Under the modes, the
 * menu opens what already runs without asking.
 */
export function PermissionModePicker({
  value,
  onChange,
  disabled,
}: PermissionModePickerProps) {
  const [pendingFull, setPendingFull] = useState(false)
  const { openGrants, openFolders } = usePermissionScreens()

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
        <DropdownMenu>
          {/* While the mode is held (a turn runs), what runs without asking
              still opens: that is when somebody wants to take it back. */}
          <DropdownMenuTrigger
            disabled={disabled && !openGrants && !openFolders}
            render={<ComposerPill aria-label="approval mode" />}
          >
            <ShieldCheck aria-hidden="true" className="size-4 shrink-0" />
            <span className="min-w-0 truncate">
              {MODES.find((mode) => mode.value === value)?.label}
            </span>
            <ChevronDown aria-hidden="true" className="size-4 shrink-0" />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="min-w-72">
            <DropdownMenuRadioGroup
              aria-label="Permissions"
              value={value}
              onValueChange={(next) => handleSelect(next as PermissionMode)}
            >
              {MODES.map((mode) => (
                <DropdownMenuRadioItem
                  key={mode.value}
                  value={mode.value}
                  disabled={disabled}
                  closeOnClick
                >
                  <span className="flex min-w-0 flex-col">
                    <span className="font-medium text-ink">{mode.label}</span>
                    <span className="text-body text-ink-faint">
                      {mode.description}
                    </span>
                  </span>
                </DropdownMenuRadioItem>
              ))}
            </DropdownMenuRadioGroup>
            <RunsWithoutAskingItems />
          </DropdownMenuContent>
        </DropdownMenu>
        {value === 'auto' ? (
          <span className="composer-fold-extra inline-flex">
            <IconButton
              label="Configure the Auto mode allowlist"
              disabled={disabled}
              onClick={openAllowlistSettings}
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
  value: PermissionMode
  onChange: (next: PermissionMode) => void
  onRequestFull: () => void
  disabled?: boolean
  className?: string
}

/** Inline permission choices for an existing navigable sheet. */
export function PermissionModePickerPanel({
  value,
  onChange,
  onRequestFull,
  disabled,
  className,
}: PermissionModePickerPanelProps) {
  return (
    <SheetOptionList
      value={value}
      disabled={disabled}
      className={className}
      onChange={(next) => {
        if (next === 'full') onRequestFull()
        else onChange(next)
      }}
      options={MODES}
    />
  )
}

/** The same at the foot of a menu of modes. */
export function RunsWithoutAskingItems() {
  const { openGrants, openFolders } = usePermissionScreens()
  if (!openGrants && !openFolders) return null
  return (
    <>
      <DropdownMenuSeparator />
      {openGrants ? (
        <DropdownMenuItem onClick={openGrants}>
          <ListChecks aria-hidden="true" />
          What runs without asking
        </DropdownMenuItem>
      ) : null}
      {openFolders ? (
        <DropdownMenuItem onClick={openFolders}>
          <Folder aria-hidden="true" />
          Filesystem access
        </DropdownMenuItem>
      ) : null}
    </>
  )
}

/** The mode sheet's way to what already runs without asking. `onLeave` closes
 *  the sheet: what opens is the chat's own. */
export function RunsWithoutAskingRows({ onLeave }: { onLeave: () => void }) {
  const { openGrants, openFolders } = usePermissionScreens()
  if (!openGrants && !openFolders) return null
  const opens = (open: () => void) => () => {
    onLeave()
    open()
  }
  return (
    <section className="mt-6" aria-label="What already runs without asking">
      <p className="mb-2 px-0.5 text-body text-ink-faint">
        What already runs without asking
      </p>
      <SheetMenuGroup>
        {openGrants ? (
          <SheetMenuRow
            icon={<ListChecks aria-hidden="true" className="size-5" />}
            label="Always allowed"
            onClick={opens(openGrants)}
          />
        ) : null}
        {openFolders ? (
          <SheetMenuRow
            icon={<Folder aria-hidden="true" className="size-5" />}
            label="Filesystem access"
            onClick={opens(openFolders)}
          />
        ) : null}
      </SheetMenuGroup>
    </section>
  )
}
