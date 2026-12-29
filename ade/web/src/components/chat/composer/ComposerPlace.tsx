import type { ReactNode, Ref } from 'react'
import type { WorktreeChoice } from '@/hooks/use-worktree-choice'
import { NewChatMachine } from './NewChatMachine'
import { NewChatWorktree } from './NewChatWorktree'

/**
 * Where the chat will work. In a new chat it is one quiet row under the box,
 * T3 Code's (`ComposerSurface.ContextStrip`): the machine, whether it gets a
 * worktree, a worker's controls (the branch) and the permissions. The headline
 * has the folder; where it asks for a first project instead (`folderInRow`),
 * the row does. Else it is a strip on top of the box with the folder in it
 * (`order` in the stylesheet). One element in one place for both, and out of
 * sight once the chat has started: a worker's control that is built anew loses
 * the worktree it is making.
 */
export function ComposerPlace({
  ref,
  below,
  strip,
  folderInRow,
  picker,
  controls,
  worktree,
  locked,
  error,
  permissions,
  children,
}: {
  ref?: Ref<HTMLDivElement>
  /** A new chat: the row under the box. */
  below: boolean
  /** The strip on top of it, where it isn't one. */
  strip: boolean
  /** The row has the folder too: nothing else on the page does. */
  folderInRow?: boolean
  /** The folder's picker, for as long as it has to stay mounted. */
  picker: ReactNode
  controls: ReactNode
  /** Whether a new chat gets a worktree of its own; without it no choice. In
   *  the strip too: a message that came back can go without one. */
  worktree?: WorktreeChoice
  locked?: boolean
  /** What is wrong with the folder. */
  error?: string | null
  permissions: ReactNode
  /** At the end of the strip. */
  children?: ReactNode
}) {
  if (!below && !picker) return null
  const problem = error ? (
    <span role="status" title={error} className="min-w-0 truncate text-warn">
      {error}
    </span>
  ) : null
  return (
    <div
      ref={ref}
      className={
        below
          ? 'composer-context-row font-inter'
          : strip
            ? 'composer-tray flex min-w-0 items-center gap-2 font-inter text-sm text-ink-faint'
            : 'hidden'
      }
    >
      <div className="flex min-w-0 flex-1 items-center gap-0.5">
        {below ? <NewChatMachine /> : null}
        <div
          data-new-chat-folder={below && folderInRow && picker ? '' : undefined}
          className={below && !folderInRow ? 'hidden' : 'contents'}
        >
          {picker}
        </div>
        {(below || strip) && worktree ? (
          <NewChatWorktree choice={worktree} disabled={locked} />
        ) : null}
        {below ? problem : null}
        <div
          data-project-controls=""
          className={
            (below || strip) && worktree?.on
              ? // The branch it switches is the folder's, not the worktree's.
                'hidden'
              : below
                ? 'flex min-w-0 items-center gap-0.5'
                : 'contents'
          }
        >
          {picker ? controls : null}
        </div>
        {below && permissions ? (
          <div data-new-chat-permissions="" className="flex shrink-0">
            {permissions}
          </div>
        ) : null}
        {strip && !below ? problem : null}
      </div>
      {strip && !below ? children : null}
    </div>
  )
}
