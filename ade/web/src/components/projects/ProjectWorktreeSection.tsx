import { useId } from 'react'
import type {
  GlobalWorktrees,
  ProjectWorktree,
  WorktreeMode,
} from '@/lib/chat-worktree'
import { ProjectSegments } from './ProjectSegments'

const MODES: readonly WorktreeMode[] = ['inherit', 'on', 'off']

function label(mode: WorktreeMode, global: GlobalWorktrees): string {
  if (mode === 'inherit')
    return global.newChats ? 'Default (Worktree)' : 'Default (Folder)'
  return mode === 'on' ? 'Worktree' : 'Folder'
}

/**
 * The project dialog's "New chats": in a git worktree of their own, in the
 * project's folder, or as the global setting says. The dialog keeps the draft
 * and sends it with `harness::projects::create|update` (`worktree`).
 */
export function ProjectWorktreeSection({
  value,
  onChange,
  global,
  error,
}: {
  value: ProjectWorktree
  onChange: (next: ProjectWorktree) => void
  global: GlobalWorktrees
  error?: string
}) {
  const ids = useId()
  return (
    <fieldset
      data-project-worktree=""
      aria-describedby={error ? `${ids}-error` : undefined}
      className="flex min-w-0 flex-col gap-2"
    >
      <legend className="mb-2 text-sm font-medium text-ink">
        New chats start in
      </legend>
      <ProjectSegments
        wrap
        name={`${ids}-mode`}
        idPrefix={ids}
        segments={MODES.map((mode) => ({
          value: mode,
          label: label(mode, global),
        }))}
        value={value.mode}
        onChange={(mode) => onChange({ ...value, mode })}
      />
      {error ? (
        <p id={`${ids}-error`} role="alert" className="text-xs text-alert">
          {error}
        </p>
      ) : null}
    </fieldset>
  )
}
