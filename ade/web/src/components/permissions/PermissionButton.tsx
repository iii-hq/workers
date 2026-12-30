import {
  type IconProps,
  Shield,
  ShieldCheck,
  ShieldOff,
  ShieldQuestion,
} from '@iii-workers/icons'
import type { ComponentType } from 'react'
import { Button } from '@/components/shadcn/button'
import { ComposerPill } from '@/components/ui/ComposerPill'
import type { PermissionMode } from '@/lib/backend/approval-settings'
import type { PermissionNote } from '@/lib/chat-permissions'
import { cn } from '@/lib/utils'
import { PermissionNoteIcon } from './PermissionNotePill'

/**
 * One shield per mode: they have to tell the modes apart alone. No lock, which
 * T3 Code has for Manual: here that is the one over Send.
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
 * it is loading, which is said and never guessed.
 */
export function PermissionButton({
  note,
  mode,
  named = false,
  onOpen,
}: {
  note?: PermissionNote | null
  mode: PermissionMode | null
  /** With its word: a new chat's row under the box has the room. */
  named?: boolean
  onOpen: () => void
}) {
  const ModeIcon = mode === null ? ShieldQuestion : PERMISSION_MODE_ICONS[mode]
  const label = note?.label ?? (mode === null ? 'loading' : MODE_LABELS[mode])
  if (named)
    return (
      <ComposerPill
        onMouseDown={(event) => event.preventDefault()}
        onClick={onOpen}
        aria-label={`Permissions: ${label}`}
        data-permission-button=""
      >
        {note ? (
          <PermissionNoteIcon note={note} className="size-4 shrink-0" />
        ) : (
          <ModeIcon
            aria-hidden
            className={cn('size-4 shrink-0', mode === 'full' && 'text-warn')}
          />
        )}
        <span className="truncate">{label}</span>
      </ComposerPill>
    )
  return (
    <Button
      variant="quiet"
      size="icon"
      className="shrink-0"
      // Like "+" beside it: a tap leaves the caret, and the keyboard, alone.
      onMouseDown={(event) => event.preventDefault()}
      onClick={onOpen}
      aria-label={`Permissions: ${label}`}
      data-permission-button=""
    >
      {note ? (
        <PermissionNoteIcon note={note} className="size-4" />
      ) : (
        <ModeIcon
          aria-hidden
          className={cn('size-4', mode === 'full' && 'text-warn')}
        />
      )}
    </Button>
  )
}
