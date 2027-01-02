/**
 * A chat's git worktree that was cleaned up, or deleted by hand, comes back
 * from its branch: the IDE worker's `shell::worktree::restore`. A worker
 * without it has nothing to bring back.
 */
import { getIiiClient } from '@/lib/iii-client'
import { errCode } from '@/lib/working-dir'

export const WORKTREE_RESTORE_FUNCTION_ID = 'shell::worktree::restore'

/** Outwaits the worker's own limit for writing the files. */
const RESTORE_TIMEOUT_MS = 660_000
/** The worker knows of no worktree in that place. */
const UNKNOWN = 'S223'

export interface RestoredWorktree {
  /** Where the chat goes on: its folder again, or the worktree's own when the
   branch has no such subfolder any more. */
  folder: string
  branch: string
  /** One sentence the person should read, such as a hook that failed. */
  note?: string
}

/** Whether the worker has it. It is internal, and the console's catalogue
 (`functionRegistered`) leaves those out. When the engine can't say, the call
 itself does. */
async function canRestore(
  client: Awaited<ReturnType<typeof getIiiClient>>,
): Promise<boolean> {
  try {
    const { functions } = await client.call<{
      functions?: { function_id?: string }[]
    }>('engine::functions::list', {
      prefix: WORKTREE_RESTORE_FUNCTION_ID,
      include_internal: true,
    })
    return (functions ?? []).some(
      (entry) => entry.function_id === WORKTREE_RESTORE_FUNCTION_ID,
    )
  } catch {
    return true
  }
}

async function restore(
  path: string,
  dryRun: boolean,
): Promise<RestoredWorktree | null> {
  const client = await getIiiClient()
  if (!(await canRestore(client))) return null
  try {
    return await client.call<RestoredWorktree>(
      WORKTREE_RESTORE_FUNCTION_ID,
      { path, dry_run: dryRun },
      dryRun ? undefined : { timeoutMs: RESTORE_TIMEOUT_MS },
    )
  } catch (err) {
    if (errCode(err) === UNKNOWN) return null
    throw err
  }
}

/** The branch the worktree at `path` would come back on, or null when it
 can't. Changes nothing. */
export async function restorableBranch(path: string): Promise<string | null> {
  try {
    return (await restore(path, true))?.branch ?? null
  } catch {
    return null
  }
}

/** Makes the worktree at `path` again. Null when there is none to make; it
 throws when one that could be made was not. */
export const restoreWorktree = (path: string) => restore(path, false)
