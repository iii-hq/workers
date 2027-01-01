/** A line between the messages: what somebody changed in the conversation. */

import type { ReactNode } from 'react'
import type { Message } from './api'
import { useWhen } from './bits'
import { isNotes } from './people'
import { Line } from './rich'
import { useScreen } from './screen'
import { changeOf } from './telling'

export function Happened({ message: m, doubt }: { message: Message; doubt: ReactNode }) {
  const { people, conversations } = useScreen()
  const when = useWhen()
  const { says, topic } = changeOf(m.happened ?? '', people)
  const notes = isNotes(conversations.find((c) => c.id === m.conversation))
  return (
    <div className="tc-event" data-message={m.id}>
      <span>
        <strong>{m.mine ? 'You' : m.person.display_name}</strong> {says}
        {topic ? <Line text={topic} /> : null}
      </span>
      {/* The chat made them itself, with the team: a time would say that the person began them then. */}
      {notes ? null : (
        <time dateTime={new Date(m.at).toISOString()} title={when.full(m.at)}>
          {when.time(m.at)}
        </time>
      )}
      {doubt}
    </div>
  )
}
