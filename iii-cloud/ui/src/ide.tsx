// Opening the console's IDE page on a folder, a file or a commit. The IDE is another worker's page, optional on older consoles.
import type { Host } from '@iii-dev/console-ui'
import { Button } from '@iii-dev/console-ui'
import { Code } from '@iii-workers/icons'
import type { Status } from './types'

/** What the IDE page understands (`ide/ui/src/page/panel-context.ts`). */
export type IdeContext =
  | { type: 'file'; path: string; line?: number }
  | { type: 'source-control'; cwd: string }
  | { type: 'commit'; cwd: string; sha: string }

export const canOpenIde = (host: Host) => !!host.panels?.open

/** Opens the IDE; false when this console cannot (then no page shows an IDE action). */
export function openInIde(host: Host, context: IdeContext): boolean {
  if (!host.panels?.open) return false
  host.panels.open({ pageId: 'ide', context })
  return true
}

/** The folder a check works in: the worktree, else the checkout. */
export const workspaceDir = (s: Status) => s.project?.workspace?.path ?? s.project?.path ?? null

/** `rel` as an absolute path in the check's folder. */
export const inWorkspace = (s: Status, rel: string, dir = workspaceDir(s)) => {
  return rel.startsWith('/') || !dir ? rel : `${dir.replace(/\/$/, '')}/${rel.replace(/^\.\//, '')}`
}

/** A small ghost button that opens the IDE at `context`; nothing when the console cannot. `what` names it for a screen reader. */
export function OpenInIde({ host, context, what }: { host: Host; context: IdeContext | null; what?: string }) {
  if (!context || !canOpenIde(host)) return null
  return (
    <Button
      size="sm"
      variant="ghost"
      aria-label={what ? `Open ${what} in the IDE` : undefined}
      onClick={() => openInIde(host, context)}
    >
      <Code aria-hidden />
      Open in IDE
    </Button>
  )
}
