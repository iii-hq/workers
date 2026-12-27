/* Rolling a Harness turn back through the worker's own change history
   (`shell::turns::revert`): the worker restores pre-image bodies from its
   blob store, so the page only names the turn and, optionally, the files. */

import type { ConfirmOptions, Host } from '@iii-dev/console-ui'
import { basename } from './paths'
import type { SessionTurnSummary } from './turns'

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

/** What to ask before a revert: of the whole turn (its `title`, and the
    `turn` for its count), or of the one file in `paths`. Unsaved edits in
    the editor go too, and are part of the one question: a second dialog in
    the place of the first would take a key held a little too long as its yes. */
export function revertQuestion(
  turn: Pick<SessionTurnSummary, 'file_count'> | undefined,
  title: string | undefined,
  unsaved: number,
  paths?: readonly string[],
): ConfirmOptions {
  const edits = unsaved === 0 ? '' : ` Unsaved changes in ${unsaved} open ${unsaved === 1 ? 'file' : 'files'} are lost too.`
  const tone = unsaved === 0 ? undefined : 'danger'
  if (paths !== undefined) {
    return {
      title: `Revert ${paths.map(basename).join(', ')}?`,
      description: `The file goes back to how it was before this turn. Later edits to it are lost.${edits}`,
      confirmLabel: 'Revert file',
      tone,
    }
  }
  const count = turn === undefined ? '' : `: ${turn.file_count} ${turn.file_count === 1 ? 'file' : 'files'}`
  return {
    title: title === undefined ? 'Revert this turn?' : `Revert "${title}"?`,
    description: `Every file this turn changed goes back to how it was before the turn${count}. Edits made after the turn to the same files are lost.${edits}`,
    confirmLabel: 'Revert turn',
    tone,
  }
}

/** The turn "Revert the last turn" means, or null while there is none to
    revert: a running one is still writing its files. */
export function lastRevertible(
  turns: readonly SessionTurnSummary[],
  runningTurnId: string | null,
): SessionTurnSummary | null {
  const last = turns[0]
  if (last === undefined || last.ended_at == null || last.turn_id === runningTurnId || last.file_count === 0)
    return null
  return last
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
