/** Under the field of a thread: the answer goes to the conversation, too. Off again once it was sent. */

import { Checkbox } from '@iii-dev/console-ui'
import type { Conversation } from './api'
import { setDraft, useDraft } from './drafts'

export function AlsoToChannel({ conversation: c, thread }: { conversation: Conversation; thread: string }) {
  const { also } = useDraft(thread)
  return (
    <div className="tc-composer__also">
      <Checkbox
        checked={also}
        label={c.kind === 'direct' ? 'Also send to the conversation' : `Also send to #${c.title}`}
        onChange={(e) => {
          const on = e.currentTarget.checked
          setDraft(thread, (d) => ({ ...d, also: on }))
        }}
      />
    </div>
  )
}
