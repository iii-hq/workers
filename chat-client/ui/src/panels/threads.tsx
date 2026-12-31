/** The threads a person is in, wherever they are: an answer is not lost once its channel was opened. */

import { Badge, EmptyState, uiClasses } from '@iii-dev/console-ui'
import { MessageSquareText } from '@iii-workers/icons'
import type { Message, ThreadItem } from '../api'
import { Avatar, useWhen } from '../bits'
import { useChat } from '../model'
import { plain } from '../plain'
import { useScreen } from '../screen'
import { Panel } from './panel'

const words = (m: Message) => (m.deleted ? 'Deleted message' : plain(m.text) || m.files[0]?.name || '')

function Row({ thread: t }: { thread: ThreadItem }) {
  const { openConversation, openThread } = useScreen()
  const when = useWhen()
  const { count = 0, unread = 0, last_at = t.last.at } = t.message.replies ?? {}
  return (
    <button
      className={`${uiClasses.listItem} tc-hit`}
      data-strong={unread > 0 ? '' : undefined}
      onClick={() => {
        openConversation(t.conversation, t.message.id)
        openThread(t.message.id)
      }}
      type="button"
    >
      <Avatar person={t.message.person} />
      <span className="tc-hit__body">
        <span className="tc-hit__head">
          <strong>{t.message.mine ? 'You' : t.message.person.display_name}</strong>
          <span>{t.kind === 'direct' ? 'direct message' : `#${t.title}`}</span>
          <time>{when.short(last_at)}</time>
        </span>
        <span className="tc-hit__title">{words(t.message)}</span>
        <span className="tc-hit__text">
          {t.last.mine ? 'You' : t.last.person.display_name}: {words(t.last)}
        </span>
        <span className="tc-hit__foot">
          {count} {count === 1 ? 'reply' : 'replies'}
          {unread > 0 ? <Badge variant="accent">{unread} new</Badge> : null}
        </span>
      </span>
    </button>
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
        <div className="tc-threads">
          {[...mine.filter(unread), ...mine.filter((t) => !unread(t))].map((t) => (
            <Row key={t.message.id} thread={t} />
          ))}
        </div>
      )}
    </Panel>
  )
}
