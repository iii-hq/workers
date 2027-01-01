import { Moon } from '@iii-workers/icons'
import type { Conversation } from './api'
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
