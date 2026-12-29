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
}

/** `path` is absolute, as the history has them. Null when none did, or nobody can say. */
export async function lastChangeOf(
  path: string,
  sessionId: string,
): Promise<ChangedIn | null> {
  try {
    const client = await getIiiClient()
    const { turns = [] } = await client.call<TurnsWire>('shell::turns::list', {
      session_id: sessionId,
    })
    let last: (typeof turns)[number] | undefined
    for (const turn of turns) {
      if (last && last.started_at > turn.started_at) continue
      if (turn.files?.some((file) => file.path === path)) last = turn
    }
    return last ? { sessionId, turnId: last.turn_id } : null
  } catch {
    return null
  }
}
