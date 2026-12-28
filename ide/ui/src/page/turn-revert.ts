/* Rolling a Harness turn back through the worker's own change history
   (`shell::turns::revert`): the worker restores pre-image bodies from its
   blob store, so the page only names the turn and, optionally, the files. */

import type { Host } from '@iii-dev/console-ui'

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
  /** Why changes of the turn may still be there that `results` doesn't name. */
  unlisted?: string | null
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

/** How many files a status note names. */
const NAMED = 3

/** A one-line account of a revert for a status note. */
export function describeRevert(result: RevertResult): string {
  const note = describeListed(result)
  return result.unlisted ? `${note}. Other changes may still be there: ${result.unlisted}` : note
}

function describeListed(result: RevertResult): string {
  const restored = result.results.filter((r) => r.success && r.action !== 'skipped').length
  if (result.failed === 0) {
    return restored === 0
      ? 'nothing to revert'
      : `reverted ${restored} ${restored === 1 ? 'file' : 'files'}`
  }
  const left = result.results.filter((r) => !r.success)
  const names = left.slice(0, NAMED).map((r) => r.path.split('/').pop())
  if (left.length > NAMED) names.push(`${left.length - NAMED} more`)
  const detail = left[0]?.error ? `: ${left[0].error}` : ''
  return `reverted ${restored}, ${result.failed} could not be reverted (${names.join(', ')})${detail}`
}
