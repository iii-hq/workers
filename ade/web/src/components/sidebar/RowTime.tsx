import uiClasses from '@iii-dev/console-ui/ui-classes'
import { useMinutesSince, useShortAge } from '@/hooks/use-minutes-since'
import type { RowActivity } from '@/lib/chat-row-activity'
import {
  ROW_STATUS_WORDS,
  rowStatus,
  rowStatusSince,
} from '@/lib/chat-row-status'
import type { Conversation } from '@/types/chat'
import './row-time.css'

/** Its own component, so a new minute draws these characters and no row. */
function Minutes({ since }: { since: number | undefined }) {
  const minutes = useMinutesSince(since)
  return minutes ? (
    <span className="row-time__minutes">{` ${minutes}`}</span>
  ) : null
}

function Age({ at }: { at: number }) {
  return useShortAge(at)
}

/** The end of a chat row: what the chat does in words, or its age at rest. */
export function RowTime({
  activity,
  conversation,
}: {
  activity: RowActivity
  conversation: Conversation
}) {
  const status = rowStatus(activity)
  if (!status) {
    return (
      <span className={uiClasses.treeItemMeta}>
        <Age at={conversation.updatedAt} />
      </span>
    )
  }
  return (
    <span className={uiClasses.treeItemMeta} data-status={status}>
      {ROW_STATUS_WORDS[status]}
      <Minutes since={rowStatusSince(activity, conversation)} />
    </span>
  )
}
