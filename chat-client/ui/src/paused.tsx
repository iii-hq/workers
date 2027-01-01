import { Moon } from '@iii-workers/icons'
import { useCallback } from 'react'
import type { Conversation } from './api'
import { awayWords, waitingIn } from './away'
import { useChat } from './model'
import { pausedWords } from './people'
import { useScreen } from './screen'

/** Over the field: who writes to somebody that takes no notices now knows it before they wait for an answer. */
export function Paused({ conversation }: { conversation: Conversation }) {
  const { people } = useScreen()
  const words = pausedWords(conversation, people)
  return words ? (
    <p className="tc-line">
      <Moon aria-hidden size={16} />
      <span>{words}</span>
    </p>
  ) : null
}

/** Over the field: nothing goes out now. What is written waits, so the field stays as it is. */
export function Away({ conversation, thread }: { conversation: Conversation; thread?: string }) {
  const { model, status } = useScreen()
  const connected = useChat(model, (s) => s.connected)
  const waiting = useChat(
    model,
    useCallback(
      (s) => waitingIn((thread ? s.threads[thread]?.replies : s.talks[conversation.id]?.messages) ?? []),
      [thread, conversation.id],
    ),
  )
  if (connected && status.online) return null
  const { headline, detail } = awayWords(waiting, connected ? null : status.machine)
  return (
    <p className="tc-line" role="status">
      <span aria-hidden className="tc-line__dot" />
      <span>
        <strong>{headline}</strong> {detail}
      </span>
    </p>
  )
}
