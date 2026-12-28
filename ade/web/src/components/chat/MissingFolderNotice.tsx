import { FolderX } from '@iii-workers/icons'
import { Button } from '@/components/shadcn/button'
import { Tray } from '@/components/ui/TrayButton'

/**
 * Above the composer while the chat's folder isn't there: moved, deleted, a
 * worktree that was cleaned up, a drive that isn't connected. Nothing is sent
 * until the folder is back or the person has said where the chat goes on.
 */
export function MissingFolderNotice({
  path,
  checking,
  onCheck,
  worktree,
  elsewhere,
}: {
  path: string
  /** It is being looked at right now. */
  checking: boolean
  onCheck: () => void
  /** It was a git worktree that can be made again: the next message does. */
  worktree?: { branch: string; onBringBack: () => void }
  /** The ways to go on in another folder. Absent: this chat can't. */
  elsewhere?: {
    /** Not now: a turn is running. */
    locked: boolean
    onChoose: () => void
    onWithoutProject: () => void
  }
}) {
  return (
    <Tray data-missing-folder="" className="mb-1">
      <div className="flex flex-col gap-2 px-3 py-2 font-inter text-sm text-ink">
        <div className="flex min-w-0 items-start gap-2">
          <FolderX aria-hidden className="mt-0.5 size-4 shrink-0 text-warn" />
          <p role="alert" className="m-0 min-w-0 flex-1 wrap-anywhere">
            {worktree
              ? "This chat's worktree was cleaned up: "
              : "This chat's folder isn't there any more: "}
            <span className="font-mono text-xs">{path}</span>
            <span className="block text-ink-faint">
              {worktree
                ? `Your next message brings it back, on branch ${worktree.branch}.`
                : elsewhere
                  ? "Nothing is sent until it's back, or until you say where to go on."
                  : "Nothing is sent until it's back."}
            </span>
          </p>
        </div>
        <div className="flex flex-wrap gap-2 pl-6">
          <Button
            size="sm"
            variant="outline"
            aria-disabled={checking || undefined}
            onClick={checking ? undefined : (worktree?.onBringBack ?? onCheck)}
          >
            {worktree
              ? checking
                ? 'Bringing it back'
                : 'Bring it back'
              : checking
                ? 'Checking'
                : 'Check again'}
          </Button>
          {elsewhere ? (
            <>
              <Button
                size="sm"
                variant="outline"
                disabled={elsewhere.locked}
                onClick={elsewhere.onChoose}
              >
                Choose folder
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={elsewhere.locked}
                onClick={elsewhere.onWithoutProject}
              >
                Go on without a project
              </Button>
            </>
          ) : null}
        </div>
      </div>
    </Tray>
  )
}
