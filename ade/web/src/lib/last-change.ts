/**
 * The last turn of a chat that changed a file, from the history the IDE's
 * worker keeps of what a chat's turns changed.
 */
import { withHome } from './download-file'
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

/** `./` says nothing about the place, and a tool call may have written it. */
const plain = (path: string) => path.replace(/\/(?:\.\/)+/g, '/')

/** `path` is absolute, or in the home folder (`~/`). Null when none did, or nobody can say. */
export async function lastChangeOf(
  path: string,
  sessionId: string,
): Promise<ChangedIn | null> {
  try {
    const client = await getIiiClient()
    // Rejects where the home folder isn't known: then nobody can say.
    const wanted = plain(await withHome(client, path))
    const { turns = [] } = await client.call<TurnsWire>('shell::turns::list', {
      session_id: sessionId,
    })
    let last: { started_at: number; turnId: string; path: string } | undefined
    for (const turn of turns) {
      if (last && last.started_at > turn.started_at) continue
      const file = turn.files?.find((file) => plain(file.path) === wanted)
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
