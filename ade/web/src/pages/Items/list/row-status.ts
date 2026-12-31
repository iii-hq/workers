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
import { checksState, isReady, waitsFor } from './rows'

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
 * The one thing an open pull request waits for, in words: failed checks, a
 * conflict, requested changes, a draft, my review, running checks, a missing
 * review, its turn in a merge queue, and last that it is ready. `null` when
 * there is nothing to say.
 */
export function rowStatus(row: ItemRow): RowStatus | null {
  const { category } = row.state
  if (category !== 'open' && category !== 'draft') return null
  const checks = checksState(row.checks)
  const more = row.checks ? countsOf(row.checks) : undefined
  if (checks === 'failed')
    return { label: 'Checks failing', tone: 'text-alert', Icon: CircleX, more }
  const conflict = conflictOf(row)
  if (conflict)
    return { label: conflict, tone: 'text-alert', Icon: TriangleAlert }
  const review = row.review ? reviewLook(row.review.state) : null
  if (row.review?.state === 'changes_requested') return review
  if (category === 'draft') return stateLook(row)
  if (row.review?.wants_me)
    return { label: 'Your review', tone: 'text-ink-faint', Icon: Eye }
  if (checks === 'running')
    return { label: 'Checks running', tone: 'text-warn', Icon: CircleDot, more }
  if (row.review?.state === 'waiting') {
    const { left } = row.review
    return review && left ? { ...review, more: `${left} more needed` } : review
  }
  const waits = waitsFor(row)
  if (waits) return { label: waits, tone: 'text-ink-faint', Icon: CircleDot }
  if (isReady(row))
    return { label: 'Ready to merge', tone: 'text-ok', Icon: CircleCheck, more }
  if (review) return review
  return checks === 'passed'
    ? { label: 'Checks passing', tone: 'text-ok', Icon: CircleCheck, more }
    : null
}
