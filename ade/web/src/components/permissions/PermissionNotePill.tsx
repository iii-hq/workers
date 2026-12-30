import { Shield, ShieldCheck, ShieldOff } from '@iii-workers/icons'
import { requestProjectDialog } from '@/components/projects/project-dialog-request'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { ComposerPill } from '@/components/ui/ComposerPill'
import {
  type PermissionNote,
  permissionNoteLeadsTo,
} from '@/lib/chat-permissions'
import { GENERAL_ANCHOR } from '@/pages/Configuration/lib/general-settings-index'
import { openGeneralSettingsRow } from '@/pages/Configuration/lib/reveal-general-row'

/** Where a note leads (`PermissionNote.opens`). */
export function openPermissionNote(note: PermissionNote) {
  const { opens } = note
  if ('workers' in opens) window.location.hash = '#/workers'
  else if ('settings' in opens) openGeneralSettingsRow(opens.settings)
  // No chat page is open that could show the project's dialog.
  else if (!requestProjectDialog({ mode: 'edit', projectId: opens.project }))
    openGeneralSettingsRow([GENERAL_ANCHOR.skipPermissions])
}

/** The shield of iii's mode that is most like it: it has to say so alone. */
export function PermissionNoteIcon({
  note,
  className,
}: {
  note: PermissionNote
  className?: string
}) {
  const Icon = note.asksNothing
    ? ShieldOff
    : note.asksFirst
      ? Shield
      : ShieldCheck
  return <Icon aria-hidden className={className} />
}

/**
 * In the place of the permission mode picker, in a chat iii's mode does not
 * decide: what holds there, with its reason in the tooltip. The pickers beside
 * it open a menu; this one leaves the chat, and says so.
 */
export function PermissionNotePill({ note }: { note: PermissionNote }) {
  const more = `${note.description} ${permissionNoteLeadsTo(note)}`
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <ComposerPill
            onClick={() => openPermissionNote(note)}
            aria-label={`Permissions: ${note.label}. ${more}`}
          >
            <PermissionNoteIcon note={note} className="size-4 shrink-0" />
            <span className="composer-fold-label truncate">{note.label}</span>
          </ComposerPill>
        }
      />
      <TooltipContent side="top" className="max-w-72">
        {more}
      </TooltipContent>
    </Tooltip>
  )
}
