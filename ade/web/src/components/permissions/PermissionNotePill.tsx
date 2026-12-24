import { ShieldCheck, ShieldOff } from '@iii-workers/icons'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ComposerPill } from '@/components/ui/ComposerPill'
import type { PermissionNote } from '@/lib/chat-permissions'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'

/** Where a note leads (`PermissionNote.opens`). */
export function openPermissionNote(note: PermissionNote) {
  if ('settings' in note.opens) openGeneralSettingsRow(note.opens.settings)
  else window.location.hash = '#/workers'
}

/** A crossed-out shield where nothing is asked: it has to say so alone. */
export function PermissionNoteIcon({
  note,
  className,
}: {
  note: PermissionNote
  className?: string
}) {
  const Icon = note.asksNothing ? ShieldOff : ShieldCheck
  return <Icon aria-hidden className={className} />
}

/**
 * In the place of the permission mode picker, in a chat iii's mode does not
 * decide: what holds there, with its reason in the tooltip.
 */
export function PermissionNotePill({ note }: { note: PermissionNote }) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <ComposerPill
            onClick={() => openPermissionNote(note)}
            aria-label={`Permissions: ${note.label}. ${note.description}`}
          >
            <PermissionNoteIcon note={note} className="size-4 shrink-0" />
            <span className="composer-fold-label truncate">{note.label}</span>
          </ComposerPill>
        }
      />
      <TooltipContent side="top" className="max-w-72">
        {note.description}
      </TooltipContent>
    </Tooltip>
  )
}
