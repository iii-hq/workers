/** What joins the chat's unsent message while the composer takes an answer. */
import type { Attachment } from '@/types/chat'
import { carryDisplacedCustomAnswerIntoPrompt } from './pendingUserInputProgress'

export interface MessageAddition {
  text: string
  attachments: Attachment[]
  /**
   * How a page's text joins, as in the composer itself: `inline` on the last
   * line, as part of the sentence, or on a `line` of its own, to the letter.
   * Without it, words of the person's: a paragraph.
   */
  join?: 'inline' | 'line'
}

/** A line only a fence stands on: words after it would break the block. */
const FENCE = /^\s*(```|~~~)/

export function messageWith(
  message: string,
  { text, join }: Pick<MessageAddition, 'text' | 'join'>,
): string {
  if (!join) return carryDisplacedCustomAnswerIntoPrompt(message, text)
  const lastLine = message.slice(message.lastIndexOf('\n') + 1)
  const inline = join === 'inline'
  if (!message.trim()) return inline ? `${text} ` : text
  if (!inline) return `${message}\n${text}`
  if (!lastLine.trim() || FENCE.test(lastLine)) return `${message}\n${text} `
  return `${message}${/\s$/.test(message) ? '' : ' '}${text} `
}
