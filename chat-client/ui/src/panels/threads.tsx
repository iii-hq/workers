/** The threads a person is in, wherever they are: an answer is not lost once its channel was opened. */

import { Badge, EmptyState } from '@iii-dev/console-ui'
import { MessageSquareText } from '@iii-workers/icons'
import type { Message, Person, ThreadItem } from '../api'
import { Avatar, useWhen } from '../bits'
import { Hit, Hits } from '../hit'
import { useChat } from '../model'
import { useScreen } from '../screen'
import { place, wordsOf } from '../telling'
import { Panel } from './panel'

const words = (m: Message, people: readonly Person[]) => (m.deleted ? 'Deleted message' : wordsOf(m, people))

function Row({ thread: t }: { thread: ThreadItem }) {
  const { people, openConversation, openThread } = useScreen()
  const when = useWhen()
  const { count = 0, unread = 0, last_at = t.last.at } = t.message.replies ?? {}
  return (
    <Hit
      at={when.short(last_at)}
      foot={
        <>
          {count} {count === 1 ? 'reply' : 'replies'}
          {unread > 0 ? <Badge variant="accent">{unread} new</Badge> : null}
        </>
      }
      glyph={<Avatar person={t.message.person} />}
      onOpen={() => {
        openConversation(t.conversation, t.message.id)
        openThread(t.message.id)
      }}
      strong={unread > 0}
      text={`${t.last.mine ? 'You' : t.last.person.display_name}: ${words(t.last, people)}`}
      title={words(t.message, people)}
      where={place(t.kind, t.title, t.message.person.display_name)}
      who={t.message.mine ? 'You' : t.message.person.display_name}
    />
  )
}

export function Threads({ onClose }: { onClose: () => void }) {
  const { model } = useScreen()
  const mine = useChat(model, (s) => s.mine)
  const unread = (t: ThreadItem) => (t.message.replies?.unread ?? 0) > 0
  return (
    <Panel onClose={onClose} title="Threads">
      {mine.length === 0 ? (
        <EmptyState
          compact
          description="The threads you begin, answer in or are named in show here, with what you have not read first."
          icon={MessageSquareText}
          title="No threads yet"
        />
      ) : (
        <Hits label="Threads">
          {[...mine.filter(unread), ...mine.filter((t) => !unread(t))].map((t) => (
            <Row key={t.message.id} thread={t} />
          ))}
        </Hits>
      )}
    </Panel>
  )
}
