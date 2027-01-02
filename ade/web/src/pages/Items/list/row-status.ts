// From T3 Code (MIT), see ade/NOTICE.
import {
  CircleCheck,
  CircleDot,
  CircleX,
  Eye,
  TriangleAlert,
} from '@iii-workers/icons'
import type { CheckCounts, ItemRow } from '../types'
import { conflictOf, type Look, reviewLook, stateLook } from './presentation'
import { checksState, waitsOn } from './rows'

export interface RowStatus extends Look {
  /** The numbers behind the word. */
  more?: string
}

function countsOf({ total, passed, failed, running, waiting }: CheckCounts) {
  const parts = [
    failed > 0 && `${failed} failed`,
    running > 0 && `${running} running`,
    `${passed} of ${total} passed`,
    !!waiting && `${waiting} waiting for a person`,
  ]
  return parts.filter(Boolean).join(', ')
}

/**
 * The one thing an open pull request waits for, in words. `null` when there is
 * nothing to say.
 */
export function rowStatus(row: ItemRow): RowStatus | null {
  const checks = checksState(row.checks)
  const more = row.checks ? countsOf(row.checks) : undefined
  const review = row.review ? reviewLook(row.review.state) : null
  const quiet = { tone: 'text-ink-faint', Icon: CircleDot }
  switch (waitsOn(row)) {
    case 'conflict':
      return {
        label: conflictOf(row) ?? 'Has conflicts',
        tone: 'text-alert',
        Icon: TriangleAlert,
      }
    case 'failed_checks':
      return {
        label: 'Checks failing',
        tone: 'text-alert',
        Icon: CircleX,
        more,
      }
    case 'changes_requested':
      return reviewLook('changes_requested')
    case 'draft':
      return stateLook({ ...row, state: { ...row.state, category: 'draft' } })
    case 'my_review':
      return { ...quiet, label: 'Your review', Icon: Eye }
    case 'running_checks':
      return { ...quiet, label: 'Checks running', tone: 'text-warn', more }
    case 'review': {
      const look = reviewLook('waiting')
      const left = row.review?.left
      return look && left ? { ...look, more: `${left} more needed` } : look
    }
    case 'behind':
      return { ...quiet, label: `Behind ${row.branch?.base ?? 'its base'}` }
    case 'queue':
      return { ...quiet, label: 'Waits its turn' }
    case 'checks':
      return { ...quiet, label: 'Waits for its checks' }
    case 'ready':
      return {
        label: 'Ready to merge',
        tone: 'text-ok',
        Icon: CircleCheck,
        more,
      }
    case 'blocked':
      return { ...quiet, label: "Can't be merged yet" }
    // Nothing it waits for is known; what is known of it is said.
    case null:
      if (row.state.category !== 'open') return null
      if (review) return review
      return checks === 'passed'
        ? { label: 'Checks passing', tone: 'text-ok', Icon: CircleCheck, more }
        : null
  }
}
