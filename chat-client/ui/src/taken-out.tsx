/** Somebody took the person out of a conversation: that is said where they were in it, with what they were writing. */

import { EmptyState, IconButton, StatusPanel } from '@iii-dev/console-ui'
import { ArrowLeft, CircleAlert, LogOut, X } from '@iii-workers/icons'
import type { Conversation } from './api'
import { CopyTextButton } from './bits'
import { useBegunIn } from './drafts'
import { useChat } from './model'
import { type Screen, useScreen } from './screen'

const notIn = (c: Conversation) => `You are not in #${c.title} any more.`

/** What was in its fields that second, saved or not. */
export function Words({
  conversation: c,
  model,
  show,
}: { conversation: Conversation } & Pick<Screen, 'model' | 'show'>) {
  const words = useBegunIn(c.id)
  const waits = useChat(model, (s) => s.begun.some((d) => d.conversation === c.id))
  if (words.length === 0) return null
  return (
    <div className="tc-kept">
      <p>What you were writing:</p>
      {words.map((text) => (
        <div className="tc-kept__words" key={text}>
          <blockquote dir="auto">{text}</blockquote>
          <CopyTextButton label="Copy" text={text} />
        </div>
      ))}
      {waits ? (
        <p>
          It is in{' '}
          <button className="tc-link" onClick={() => show({ is: 'drafts', tab: 'drafts' })} type="button">
            Drafts & sent
          </button>
          , too.
        </p>
      ) : null}
    </div>
  )
}

/** In the place of a private channel: nothing of it can be shown any more. */
export function TakenOut({ conversation: c, onBack }: { conversation: Conversation; onBack: () => void }) {
  const { narrow, model, show } = useScreen()
  return (
    <section aria-label={`#${c.title}`} className="tc-talk">
      <header className="tc-bar">
        {narrow ? (
          <IconButton label="Back to conversations" onClick={onBack} size="md">
            <ArrowLeft size={16} />
          </IconButton>
        ) : null}
        <span className="tc-bar__title">
          <strong>{c.title}</strong>
        </span>
      </header>
      <div className="tc-out" role="status">
        <EmptyState compact description="Somebody in it can add you again." icon={LogOut} title={notIn(c)} />
        <Words conversation={c} model={model} show={show} />
      </div>
    </section>
  )
}

/** Over an open channel: what was said in it can still be read. */
export function TakenOutOfOpen({
  conversation: c,
  onSeen,
  ...words
}: {
  conversation: Conversation
  onSeen: () => void
} & Pick<Screen, 'model' | 'show'>) {
  return (
    <StatusPanel
      action={
        <IconButton label="Dismiss" onClick={onSeen} size="xs">
          <X size={16} />
        </IconButton>
      }
      className="tc-over"
      detail={<Words conversation={c} {...words} />}
      headline={notIn(c)}
      icon={<CircleAlert size={16} />}
      role="status"
      variant="warn"
    />
  )
}
