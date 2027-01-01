import { X } from '@iii-workers/icons'
import type { ReactNode } from 'react'
import { useEffect, useState } from 'react'
import { FolderGlyph } from '@/components/projects/ProjectDot'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { IconButton } from '@/components/ui/IconButton'
import { hashForWorkersConfiguration } from '@/hooks/use-hash-route'
import { getShellHostRoots } from '@/lib/backend/shell-roots'

// viewport: phone chrome — the gutters of the phone sheet vs the dialog; see
// viewport-breakpoint-conformance.test.ts.

const SHELL_HOST_ROOTS_HASH = hashForWorkersConfiguration('ide', [
  'fs',
  'host_roots',
])

interface FilesystemAccessDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The conversation's session workspace — always allowed, no revoke. */
  workingDir?: string | null
  /** Session-scoped granted dirs (plain path strings). */
  grants: string[]
  /** False when the harness's filesystem-grants functions aren't registered. */
  grantsSupported: boolean
  onRevoke: (root: string) => void | Promise<void>
  /** Called on open so the grants list is fresh. */
  onRefreshGrants: () => void | Promise<void>
  /** Shows a hint that revoking mid-turn may make the agent ask again. */
  sessionBusy?: boolean
  /** Whether the working directory is an enforced boundary with approval recovery. */
  workspaceScoped: boolean
}

/**
 * Folder-access management surface (§5): three stacked groups — the
 * session's workspace (always allowed, no revoke), this session's one-shot
 * grants (revocable), and shell's permanent `fs.host_roots` (read-only,
 * deep-links to the existing editor). Opened from the prompt-card footer
 * link and the ChatView working-dir footer row.
 */
export function FilesystemAccessDialog({
  open,
  onOpenChange,
  workingDir,
  grants,
  grantsSupported,
  onRevoke,
  onRefreshGrants,
  sessionBusy,
  workspaceScoped,
}: FilesystemAccessDialogProps) {
  const [shellRoots, setShellRoots] = useState<string[] | null>(null)

  useEffect(() => {
    if (!open) return
    void onRefreshGrants()
    void getShellHostRoots().then(setShellRoots)
  }, [open, onRefreshGrants])

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        variant="sheet"
        className="flex max-h-[85dvh] flex-col overflow-hidden sm:max-w-lg"
      >
        <div className="flex shrink-0 flex-col gap-1 pr-10 max-sm:pl-2">
          <DialogTitle>Filesystem access</DialogTitle>
          <DialogDescription>
            {workspaceScoped
              ? 'Folders the agent can read and write in this conversation.'
              : 'The working directory sets where commands start; IDE configuration controls access.'}
          </DialogDescription>
        </div>
        <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto overscroll-contain px-2 pb-2 sm:px-0">
          {!workspaceScoped ? (
            <p className="text-sm text-pretty text-ink-faint">
              Filesystem approvals are off. Access uses the IDE defaults shown
              below.
            </p>
          ) : null}

          <FolderGroup title="Workspace">
            {workingDir ? (
              <FolderRow
                path={workingDir}
                note={
                  workspaceScoped
                    ? 'Always allowed. Change it with the directory picker.'
                    : 'Command starting folder, not an access boundary'
                }
              />
            ) : (
              <Nothing>No working directory set.</Nothing>
            )}
          </FolderGroup>

          {workspaceScoped && grantsSupported ? (
            <FolderGroup
              title="Allowed this session"
              note={
                sessionBusy && grants.length > 0
                  ? 'The agent is running: revoking a folder it is using makes it ask again.'
                  : undefined
              }
            >
              {grants.length === 0 ? (
                <Nothing>Nothing granted beyond the workspace.</Nothing>
              ) : (
                grants.map((dir) => (
                  <FolderRow key={dir} path={dir}>
                    <IconButton
                      label={`revoke access to ${dir}`}
                      tooltip="Revoke this session's access"
                      size="touch"
                      onClick={() => void onRevoke(dir)}
                    >
                      <X className="size-4" aria-hidden />
                    </IconButton>
                  </FolderRow>
                ))
              )}
            </FolderGroup>
          ) : null}

          <FolderGroup title="Always allowed, all sessions">
            {shellRoots === null ? (
              <Nothing>Loading…</Nothing>
            ) : shellRoots.length === 0 ? (
              <Nothing>No permanent roots configured.</Nothing>
            ) : (
              shellRoots.map((dir) => <FolderRow key={dir} path={dir} />)
            )}
          </FolderGroup>
        </div>
        <a
          href={SHELL_HOST_ROOTS_HASH}
          onClick={() => onOpenChange(false)}
          className="flex min-h-11 shrink-0 items-center border-t border-edge text-sm text-accent-ink hover:underline max-sm:px-2 sm:pt-3"
        >
          Edit in IDE configuration
        </a>
      </DialogContent>
    </Dialog>
  )
}

function FolderGroup({
  title,
  note,
  children,
}: {
  title: string
  note?: string
  children: ReactNode
}) {
  return (
    <section aria-label={title} className="flex flex-col">
      <h3 className="text-body text-ink-faint">{title}</h3>
      {note ? (
        <p className="pt-0.5 text-body text-pretty text-ink-faint">{note}</p>
      ) : null}
      <div className="flex flex-col divide-y divide-edge">{children}</div>
    </section>
  )
}

/** A folder, whole: what is allowed is not cut. */
function FolderRow({
  path,
  note,
  children,
}: {
  path: string
  note?: string
  children?: ReactNode
}) {
  return (
    <div className="flex min-h-11 min-w-0 items-center gap-2.5 py-1">
      <FolderGlyph className="shrink-0" />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="font-geist-mono text-body wrap-anywhere text-ink">
          {path}
        </span>
        {note ? <span className="text-body text-ink-faint">{note}</span> : null}
      </span>
      {children}
    </div>
  )
}

function Nothing({ children }: { children: ReactNode }) {
  return (
    <p className="flex min-h-11 items-center text-sm text-ink-faint">
      {children}
    </p>
  )
}
