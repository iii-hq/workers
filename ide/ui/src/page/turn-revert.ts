/* Rolling a Harness turn back through the worker's own change history
   (`shell::turns::revert`): the worker restores pre-image bodies from its
   blob store, so the page only names the turn and, optionally, the files. */

import type { Host } from '@iii-dev/console-ui'

export interface RevertFileResult {
  path: string
  kind: string
  action: 'restored' | 'removed' | 'moved-back' | 'skipped' | 'left' | 'unavailable' | string
  success: boolean
  error?: string | null
}

export interface RevertResult {
  session_id: string
  turn_id: string
  results: RevertFileResult[]
  reverted: number
  failed: number
  /** New files that stay, by path: commands made, changed or moved them. */
  left?: string[]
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

/** What a person should know before a whole turn is undone. No number: the kinds on a
    turn's list say what was reported of a file, not whether it is new, so nobody knows
    yet how many go back. */
export function describeTurnRevert(unlisted?: string | null): string {
  const parts = [
    'The files this turn changed go back to how they were before it.',
    'New files go only if they still hold exactly what a file function wrote; the others stay and are named afterwards.',
  ]
  if (unlisted) parts.push(`The turn may have changed more, and that stays as it is now: ${unlisted}.`)
  parts.push('Later edits to files that go back are lost.')
  return parts.join(' ')
}

/** How many files a status note names. */
const NAMED = 3
/** How many of the new files that stay, for whoever wants to delete them. */
const LEFT_NAMED = 20

/** A one-line account of a revert for a status note; `pathOf` shortens a path. */
export function describeRevert(result: RevertResult, pathOf = (path: string) => path): string {
  const left = result.left ?? []
  const isDone = result.results.some((r) => r.success && r.action !== 'skipped') || result.failed > 0
  const parts = isDone || left.length === 0 ? [describeListed(result)] : []
  if (left.length > 0) {
    const names = left.slice(0, LEFT_NAMED).map(pathOf)
    if (left.length > LEFT_NAMED) names.push(`${left.length - LEFT_NAMED} more`)
    parts.push(`New files that stay, as they can be the only copies: ${names.join(', ')}`)
  }
  if (result.unlisted) parts.push(`Other changes may still be there: ${result.unlisted}`)
  return parts.join('. ')
}

function describeListed(result: RevertResult): string {
  const restored = result.results.filter((r) => r.success && r.action !== 'skipped').length
  if (result.failed === 0) {
    return restored === 0
      ? 'nothing to revert'
      : `reverted ${restored} ${restored === 1 ? 'file' : 'files'}`
  }
  const left = result.results.filter((r) => !r.success && r.action !== 'left')
  const names = left.slice(0, NAMED).map((r) => r.path.split('/').pop())
  if (left.length > NAMED) names.push(`${left.length - NAMED} more`)
  const detail = left[0]?.error ? `: ${left[0].error}` : ''
  return `reverted ${restored}, ${result.failed} could not be reverted (${names.join(', ')})${detail}`
}
