import {
  groupTimelineActivities,
  observerActivityRows,
  type TimelineMessageListRow,
  timelineActivityPresentationKey,
} from '@/components/observer-activity/grouping'
import type { Message } from '@/types/chat'
import { functionCallGroups } from './function-call-groups'
import { mergeThoughtRuns } from './thought-runs'
import { type FlatTimelineRow, flattenTimelineRows } from './transcript-window'

/** The rows `MessageList` makes of a transcript, before it windows them. */
export const timelineRows = (
  messages: readonly Message[],
): TimelineMessageListRow[] =>
  mergeThoughtRuns(
    groupTimelineActivities(observerActivityRows(functionCallGroups(messages))),
  )

/**
 * Rows keyed as the whole chat keys them. A batch is named after its first
 * call: without this it would be renamed, and so mounted anew, when that call
 * succeeds and hides while an approval beside it is being answered. With no
 * messages to go by, nothing is hidden and the rows stand.
 */
export function withWholeBatchKeys(
  rows: FlatTimelineRow[],
  allMessages: readonly Message[] | null,
  knownKeys: ReadonlySet<string>,
): FlatTimelineRow[] {
  if (!allMessages) return rows
  const keyOfItem = new Map<string, string>()
  for (const row of flattenTimelineRows(timelineRows(allMessages), knownKeys)) {
    if (row.kind !== 'activity-group') continue
    for (const item of row.row.items) {
      keyOfItem.set(timelineActivityPresentationKey(item), row.key)
    }
  }
  // A marker can stand inside a run of events: only one part has its name.
  const used = new Set<string>()
  return rows.map((row) => {
    if (row.kind !== 'activity-group') return row
    const first = timelineActivityPresentationKey(row.row.items[0])
    const whole = keyOfItem.get(first) ?? row.key
    const key = used.has(whole) ? `${whole}:${first}` : whole
    used.add(whole)
    return { ...row, key }
  })
}
