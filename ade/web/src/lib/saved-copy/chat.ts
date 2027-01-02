/**
 * The end of a chat as this browser keeps it: what the person typed and what
 * the agent answered, as text. Every field that is saved is named here.
 *
 * Left out on purpose: function calls with their arguments and results,
 * thoughts, notices, files and pictures, and what a worker or an observer
 * wrote in the person's place or into their message. A reply that is still
 * being written, was stopped or failed is left out too: a copy must not look
 * like an answer that ended there. Secrets with a known shape are masked.
 */

import { isSummaryPrompt, SIDE_CHAT_QUESTION_KEY } from '@/lib/chat-aside'
import { INJECTED_TAGS } from '@/lib/conversation-import'
import type { Conversation, Message } from '@/types/chat'
import { maskedOrNothing } from './mask'

/** The last messages of a chat. */
const MESSAGES = 30

export interface SavedMessage {
  id: string
  role: 'user' | 'assistant'
  text: string
  at: number
}

/** A chat a person writes in. One about a held call opens with the call. */
export function isSavedChat(conversation: Conversation): boolean {
  return (
    !conversation.draft &&
    (conversation.kind ?? 'user') === 'user' &&
    conversation.sessionMetadata?.[SIDE_CHAT_QUESTION_KEY] === undefined
  )
}

function kept(
  message: Message,
): message is Extract<Message, { role: SavedMessage['role'] }> {
  if (message.role === 'assistant')
    return (
      !message.streaming &&
      !message.unfinished &&
      message.stopReason !== 'aborted' &&
      message.stopReason !== 'error'
    )
  return (
    message.role === 'user' &&
    !message.notification &&
    !message.reaction &&
    !message.spawn &&
    !message.validation &&
    !message.upload &&
    !isSummaryPrompt(message.content)
  )
}

const TAG = /<([a-z][\w:-]*)(?=[\s>])/gi
const CLOSE_OR_NEWLINE = /<\/([a-z][\w:-]*)>|\n/gi
/** A picture written into the text itself. */
const DATA_URL = /data:[^\s,)"']*,[^\s)"']+/gi

/**
 * What was typed, up to the first block that was put in: the body of a slash
 * command, what a mention was read as, a workflow's input, an editor's
 * selection. Nothing after the first block is kept. So typed markup over
 * several lines ends the text too: a copy may lose words, never keep what
 * nobody wrote.
 */
export function typedText(content: string): string {
  // An opening tag starts a block if it precedes the last newline before
  // its last matching close. Keep the original case of each name.
  const newlineBeforeClose = new Map<string, number>()
  let newline = -1
  for (const match of content.matchAll(CLOSE_OR_NEWLINE)) {
    if (match[1]) newlineBeforeClose.set(match[1], newline)
    else newline = match.index
  }
  for (const match of content.matchAll(TAG)) {
    const tag = match[1]
    const block = (newlineBeforeClose.get(tag) ?? -1) > match.index
    if (!block && !INJECTED_TAGS.has(tag.toLowerCase())) continue
    const before = content.slice(0, match.index).trimEnd()
    return before && `${before} …`
  }
  return content.trim()
}

export function savedMessages(messages: readonly Message[]): SavedMessage[] {
  const saved: SavedMessage[] = []
  for (let n = messages.length - 1; n >= 0 && saved.length < MESSAGES; n--) {
    const message = messages[n]
    if (!kept(message)) continue
    const written =
      message.role === 'user' ? typedText(message.content) : message.content
    if (!written.trim()) continue
    const text = maskedOrNothing(written.replace(DATA_URL, ''))
    if (text === undefined) continue
    saved.push({
      id: message.id,
      role: message.role,
      text,
      at: message.createdAt,
    })
  }
  return saved.reverse()
}
