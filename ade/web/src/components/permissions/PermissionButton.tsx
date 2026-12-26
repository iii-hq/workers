import {
  type IconProps,
  Lock,
  Shield,
  ShieldCheck,
  ShieldOff,
} from '@iii-workers/icons'
import type { ComponentType } from 'react'
import { Button } from '@/components/shadcn/button'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { PermissionNote } from '@/lib/chat-permissions'
import { PermissionNoteIcon } from './PermissionNotePill'

/** One icon per mode, T3 Code's: they have to tell the modes apart alone. */
export const PERMISSION_MODE_ICONS: Record<
  PermissionMode,
  ComponentType<IconProps>
> = { manual: Lock, auto: ShieldCheck, full: ShieldOff }

const MODE_LABELS: Record<PermissionMode, string> = {
  manual: 'Manual',
  auto: 'Auto',
  full: 'Full',
}

/**
 * The permissions as an icon in a phone's composer, where there is no room
 * for a word: always in sight, one tap from the choice. `mode` is null while
 * it is loading, which is said and never guessed.
 */
export function PermissionButton({
  note,
  mode,
  onOpen,
}: {
  note?: PermissionNote | null
  mode: PermissionMode | null
  onOpen: () => void
}) {
  const ModeIcon = mode === null ? Shield : PERMISSION_MODE_ICONS[mode]
  const label = note?.label ?? (mode === null ? 'loading' : MODE_LABELS[mode])
  return (
    <Button
      variant="quiet"
      size="icon"
      className="shrink-0"
      // Like "+" beside it: a tap leaves the caret, and the keyboard, alone.
      onPointerDown={(event) => event.preventDefault()}
      onClick={onOpen}
      aria-label={`Permissions: ${label}`}
      data-permission-button=""
    >
      {note ? (
        <PermissionNoteIcon note={note} className="size-4" />
      ) : (
        <ModeIcon aria-hidden className="size-4" />
      )}
    </Button>
  )
}
