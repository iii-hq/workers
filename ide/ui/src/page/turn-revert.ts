/* Rolling a Harness turn back through the worker's own change history
   (`shell::turns::revert`): the worker restores pre-image bodies from its
   blob store, so the page only names the turn and, optionally, the files. */

import type { Host } from '@iii-dev/console-ui'
import { basename } from './paths'
import { type SessionTurnSummary, turnTitle } from './turns'

export interface RevertFileResult {
  path: string
  kind: string
  action: 'restored' | 'removed' | 'moved-back' | 'skipped' | 'unavailable' | string
  success: boolean
  error?: string | null
}

export interface RevertResult {
  session_id: string
  turn_id: string
  results: RevertFileResult[]
  reverted: number
  failed: number
}

export async function revertTurn(
  host: Host,
  sessionId: string,
  turnId: string,
  paths?: readonly string[],
): Promise<RevertResult> {
  return host.iii.call<RevertResult>('shell::turns::revert', {
    session_id: sessionId,
    turn_id: turnId,
    ...(paths !== undefined ? { paths: [...paths] } : {}),
  })
}

/** The newest of `turns` that changed a file: one that only answered has nothing to
    put back. */
export function lastWithChanges(turns: readonly SessionTurnSummary[]): SessionTurnSummary | undefined {
  return turns.find((turn) => turn.file_count > 0)
}

/** What to ask before a turn, or only `paths` of it, goes back. `turns` are the
    chat's, newest first; `unsaved` is how many files have edits in the editor that
    go as well: all of them with a turn, only its own with a file. One question for
    both, since a second one would open with the focus where the first was
    confirmed. */
export function revertQuestion(
  turns: readonly SessionTurnSummary[],
  turnId: string,
  paths?: readonly string[],
  unsaved = 0,
): { title: string; description: string; confirmLabel: string } {
  if (paths?.length === 1) {
    return {
      title: `Revert ${basename(paths[0])}?`,
      description: `The file goes back to how it was before this turn. Later edits to it are lost${unsaved === 0 ? '' : ', also the unsaved ones'}.`,
      confirmLabel: 'Revert file',
    }
  }
  const index = turns.findIndex((turn) => turn.turn_id === turnId)
  const turn = turns[index]
  const also =
    unsaved === 0 ? '' : ` So are the unsaved changes in ${unsaved} open ${unsaved === 1 ? 'file' : 'files'}.`
  const files = turn ? `: ${turn.file_count} ${turn.file_count === 1 ? 'file' : 'files'}` : ''
  return {
    title: turn ? `Revert "${turnTitle(turn, turns.length - index)}"?` : 'Revert this turn?',
    description: `Every file this turn changed goes back to how it was before the turn${files}. Edits made after the turn to the same files are lost.${also}`,
    confirmLabel: 'Revert turn',
  }
}

/** A one-line account of a revert for a status note. */
export function describeRevert(result: RevertResult): string {
  const restored = result.results.filter((r) => r.success && r.action !== 'skipped').length
  if (result.failed === 0) {
    return restored === 0
      ? 'nothing to revert'
      : `reverted ${restored} ${restored === 1 ? 'file' : 'files'}`
  }
  const first = result.results.find((r) => !r.success)
  const detail = first?.error ? `: ${first.error}` : ''
  return `reverted ${restored}, ${result.failed} could not be reverted${detail}`
}
