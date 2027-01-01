/**
 * Worktrees made ahead of a new chat's message that no message has taken yet.
 * They are noted in the browser, so that one a closed tab leaves behind is
 * removed by the next.
 */
import { getIiiClient } from '@/lib/iii-client'

export const WORKTREE_REMOVE_FUNCTION_ID = 'shell::worktree::remove'
/** So long after the last letter a worktree still waits for its message. */
export const WAITS_MS = 10 * 60_000

const KEY = 'iii.worktrees-ahead'

/** Each one's folder, and when its message was last written at. */
function noted(): Record<string, number> {
  try {
    const raw = JSON.parse(localStorage.getItem(KEY) ?? '{}')
    return raw && typeof raw === 'object' ? raw : {}
  } catch {
    return {}
  }
}

function note(change: (all: Record<string, number>) => void): void {
  const all = noted()
  change(all)
  try {
    if (Object.keys(all).length) localStorage.setItem(KEY, JSON.stringify(all))
    else localStorage.removeItem(KEY)
  } catch {
    // Without it, one that a closed tab leaves behind stays.
  }
}

export function noteAhead(path: string): void {
  note((all) => {
    all[path] = Date.now()
  })
}

/** A chat works in it from now on. */
export function taken(path: string): void {
  note((all) => {
    delete all[path]
  })
}

/** Removes one. The worker refuses where anything would be lost or runs. */
export async function takeBack(path: string): Promise<void> {
  taken(path)
  try {
    const client = await getIiiClient()
    await client.call(WORKTREE_REMOVE_FUNCTION_ID, { path })
  } catch {
    // It stays, and Settings lists it.
  }
}

/** Removes those of tabs that are gone. A tab that is there has either renewed
    its note or removed its worktree by then. */
export async function takeBackLeftOvers(): Promise<void> {
  const before = Date.now() - 2 * WAITS_MS
  const old = Object.entries(noted()).filter(([, at]) => !(at > before))
  await Promise.all(old.map(([path]) => takeBack(path)))
}
