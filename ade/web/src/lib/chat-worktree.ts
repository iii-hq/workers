/**
 * A new chat in a git worktree of its own: the setting as it comes off the
 * wire, and which one applies to a chat. `chat-start.ts` makes the worktree.
 *
 * - **Global** (`harness::chat-settings`): `worktrees {new_chats,
 *   from_remote}`. A harness without it leaves the key out, and every control
 *   hides.
 * - **One chat** (`Conversation.pickedWorktree`): the person's pick before the
 *   first message; it wins over both.
 * - **Project** (the record's `worktree`): `{mode: "inherit" | "on" | "off"}`;
 *   absent or unreadable is `inherit`.
 *
 * The IDE worker makes the worktree (`shell::worktree::create`), as
 * `<repo>.<branch>` beside the repository.
 */
import type { ChatProject } from '@/lib/backend/projects'

export const WORKTREE_CREATE_FUNCTION_ID = 'shell::worktree::create'

export interface GlobalWorktrees {
  newChats: boolean
  fromRemote: boolean
}

export type WorktreeMode = 'inherit' | 'on' | 'off'

export interface ProjectWorktree {
  mode: WorktreeMode
}

function record(raw: unknown): Record<string, unknown> | null {
  return raw && typeof raw === 'object' && !Array.isArray(raw)
    ? (raw as Record<string, unknown>)
    : null
}

/** `worktrees` out of a chat settings answer; null when the harness has none. */
export function parseGlobalWorktrees(
  settings: Record<string, unknown> | null | undefined,
): GlobalWorktrees | null {
  const raw = record(settings?.worktrees)
  if (!raw) return null
  return {
    newChats: raw.new_chats === true,
    fromRemote: raw.from_remote !== false,
  }
}

export function parseProjectWorktree(raw: unknown): ProjectWorktree {
  const mode = record(raw)?.mode
  return { mode: mode === 'on' || mode === 'off' ? mode : 'inherit' }
}

/** The project's setting as it is sent. It replaces the `stored` one, so what
    that says beside the mode goes along as it is. */
export function sentProjectWorktree(
  value: ProjectWorktree,
  stored?: unknown,
): ProjectWorktree {
  return { ...record(stored), ...value }
}

export interface WorktreeStart {
  /** A commit to start at; absent is the repository's default branch. */
  commit?: string
  fromRemote: boolean
}

/** How a new chat's worktree starts, or null when it gets none. `picked` is
    what the person chose for this one chat, and wins over both settings. */
export function worktreeStart(
  global: GlobalWorktrees | null,
  project: Pick<ChatProject, 'worktree'> | null | undefined,
  picked?: boolean,
): WorktreeStart | null {
  if (!global) return null
  const own = parseProjectWorktree(project?.worktree)
  const on =
    picked ?? (own.mode === 'inherit' ? global.newChats : own.mode === 'on')
  if (!on) return null
  return { fromRemote: global.fromRemote }
}

export interface CreatedWorktree {
  path: string
  /** Where the chat works: the folder it was started in, inside the worktree. */
  folder: string
  branch: string
  /** What the branch started from, such as `origin/main`. */
  base?: string
  /** The commit a new branch was made at. */
  commit?: string
  /** One sentence the person should read, such as an unreachable remote. */
  note?: string
  /** False when the branch had this worktree already. */
  created?: boolean
  /** The folder the chat was started in, and its project. */
  origin?: { dir: string; project: ChatProject | null }
}

/** The line in the chat that says where it works. */
export function worktreeNotice(made: CreatedWorktree): string {
  const from = made.base ? `, from ${made.base}` : ''
  const said = [
    `this chat works in its own worktree ${made.folder}, on branch ${made.branch}${from}.`,
  ]
  if (made.note) said.push(made.note)
  return said.join(' ')
}
