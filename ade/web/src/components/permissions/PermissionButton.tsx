import {
  type IconProps,
  Shield,
  ShieldCheck,
  ShieldOff,
  ShieldQuestion,
} from '@iii-workers/icons'
import type { ComponentType } from 'react'
import { ComposerPill } from '@/components/ui/ComposerPill'
import { IconButton } from '@/components/ui/IconButton'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { PermissionNote } from '@/lib/chat-permissions'
import { PermissionNoteIcon } from './PermissionNotePill'

/**
 * One shield per mode: they have to tell the modes apart alone. No lock for
 * Manual, as T3 Code has: in this composer a lock says a choice is fixed.
 */
export const PERMISSION_MODE_ICONS: Record<
  PermissionMode,
  ComponentType<IconProps>
> = { manual: Shield, auto: ShieldCheck, full: ShieldOff }

const MODE_LABELS: Record<PermissionMode, string> = {
  manual: 'Manual',
  auto: 'Auto',
  full: 'Full',
}

/**
 * The permissions as an icon in a phone's composer, where there is no room
 * for a word: always in sight, one tap from the choice. `mode` is null while
 * it is loading, or could not be read, which is said and never guessed.
 */
export function PermissionButton({
  note,
  mode,
  loading = true,
  named = false,
  onOpen,
}: {
  note?: PermissionNote | null
  mode: PermissionMode | null
  /** Whether a mode that is null is still being read. */
  loading?: boolean
  /** With its word: a new chat's row under the box has the room. */
  named?: boolean
  onOpen: () => void
}) {
  const ModeIcon = mode === null ? ShieldQuestion : PERMISSION_MODE_ICONS[mode]
  const unknown = loading ? 'loading' : 'unknown'
  const label = note?.label ?? (mode === null ? unknown : MODE_LABELS[mode])
  if (named)
    return (
      <ComposerPill
        onPointerDown={(event) => event.preventDefault()}
        onClick={onOpen}
        aria-label={`Permissions: ${label}`}
        data-permission-button=""
      >
        {note ? (
          <PermissionNoteIcon note={note} className="size-4 shrink-0" />
        ) : (
          <ModeIcon aria-hidden className="size-4 shrink-0" />
        )}
        <span className="truncate">{label}</span>
      </ComposerPill>
    )
  return (
    <IconButton
      variant="quiet"
      className="shrink-0"
      // Like "+" beside it: a tap leaves the caret, and the keyboard, alone.
      onPointerDown={(event) => event.preventDefault()}
      onClick={onOpen}
      label={`Permissions: ${label}`}
      data-permission-button=""
    >
      {note ? (
        <PermissionNoteIcon note={note} className="size-4" />
      ) : (
        <ModeIcon aria-hidden className="size-4" />
      )}
    </IconButton>
  )
}
