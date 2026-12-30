/**
 * The last turn of a chat that changed a file, from the history the IDE's
 * worker keeps of what a chat's turns changed.
 */
import { getIiiClient } from './iii-client'

interface TurnsWire {
  turns?: {
    turn_id: string
    started_at: number
    files?: { path: string }[]
  }[]
}

export interface ChangedIn {
  sessionId: string
  turnId: string
  /** The file, as the history has it. */
  path: string
}

/** `~/a.ts` fits the file of that name in any home folder: only the worker
    knows which it is, and a chat hardly changes the same one in two. */
const fits = (path: string, changed: string) =>
  path.startsWith('~/') ? changed.endsWith(path.slice(1)) : changed === path

/** `path` is absolute, or in the home folder (`~/`). Null when none did, or nobody can say. */
export async function lastChangeOf(
  path: string,
  sessionId: string,
): Promise<ChangedIn | null> {
  try {
    const client = await getIiiClient()
    const { turns = [] } = await client.call<TurnsWire>('shell::turns::list', {
      session_id: sessionId,
    })
    let last: { started_at: number; turnId: string; path: string } | undefined
    for (const turn of turns) {
      if (last && last.started_at > turn.started_at) continue
      const file = turn.files?.find((file) => fits(path, file.path))
      if (file)
        last = {
          started_at: turn.started_at,
          turnId: turn.turn_id,
          path: file.path,
        }
    }
    return last ? { sessionId, turnId: last.turnId, path: last.path } : null
  } catch {
    return null
  }
}
