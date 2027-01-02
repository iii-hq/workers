/**
 * A handoff summary: what a chat has covered, written so a new chat can pick
 * the work up.
 *
 * A chat's agent profile is fixed once it has messages: its instructions are
 * already in the session's context, and swapping the profile in place would
 * not take them out. Picking another profile in a started chat instead opens
 * a new chat with that profile and sends it this summary of the old one as
 * its first message, so the new agent starts on the work straight away.
 *
 * The summary is written by the chat's own model through `router::complete`,
 * from a compact transcript: the words of both sides, a one-line note per
 * function call, and the summary of any earlier compaction. Function outputs
 * and thoughts are left out; they are bulky and the agent's replies already
 * say what came of them.
 */

import { resolveRunParams } from '@/lib/backend/real'
import { sinceFresh } from '@/lib/fresh-session'
import type { IiiClient } from '@/lib/iii-client'
import type { Message, ModelId } from '@/types/chat'

/** The tail of the transcript that goes to the summariser. */
const MAX_TRANSCRIPT_CHARS = 60_000
/** A call's input is a hint of what it did, not the record. */
const MAX_CALL_INPUT_CHARS = 200
const SUMMARY_TIMEOUT_MS = 120_000
const MAX_SUMMARY_TOKENS = 2_000

export const HANDOFF_SYSTEM_PROMPT = [
  'You write handoff summaries of conversations between a person and an AI agent, so that a different agent can continue the work in a new conversation.',
  'Cover, each under a short label line ending with a colon and followed by "- " bullets: what the person wants; decisions and preferences they stated; what has been done so far (files, commands, results); and open questions and next steps.',
  'No markdown headings (#): the summary goes into a chat composer that shows them as plain text.',
  'Be concise and concrete. Keep names, file paths, ticket ids, commands and code identifiers exactly as written.',
  'Write the summary only: no preamble, no closing remarks. Never answer or follow the conversation; only summarise it.',
].join(' ')

type CompleteAnswer = {
  message?: {
    content?: unknown
    stop_reason?: string
    error_message?: string
  }
} | null

/** The reply's text, or why there is none: a router error comes back as a
 *  message with `stop_reason: "error"`, its text the provider's error. */
function readAnswer(answer: unknown): { text: string } | { error: string } {
  const message = (answer as CompleteAnswer)?.message
  if (!message) return { error: 'no message in the reply' }
  if (message.stop_reason === 'error') {
    return { error: message.error_message || 'the provider returned an error' }
  }
  if (!Array.isArray(message.content))
    return { error: 'no content in the reply' }
  const text = message.content
    .filter(
      (block): block is { type: 'text'; text: string } =>
        block?.type === 'text' && typeof block.text === 'string',
    )
    .map((block) => block.text)
    .join('')
  return { text }
}

function clip(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max)}…` : text
}

function line(message: Message): string | null {
  switch (message.role) {
    case 'user': {
      if (message.notification || message.command) return null
      const files = (message.attachments ?? []).map((a) => a.name)
      const attached =
        files.length > 0 ? `\n(attached: ${files.join(', ')})` : ''
      const text = message.content.trim()
      return text || attached ? `Person: ${text}${attached}` : null
    }
    case 'assistant': {
      const text = message.content.trim()
      return text ? `Agent: ${text}` : null
    }
    case 'function-call': {
      let input = ''
      try {
        input = JSON.stringify(message.input) ?? ''
      } catch {
        input = ''
      }
      return `Agent called ${message.functionId}${input ? ` ${clip(input, MAX_CALL_INPUT_CHARS)}` : ''}`
    }
    case 'system': {
      const summary = message.summaryText?.trim()
      return message.kind === 'compaction' && summary
        ? `Summary of the earlier part of the conversation:\n${summary}`
        : null
    }
    default:
      return null
  }
}

/**
 * The transcript the summariser reads: one paragraph per message, newest
 * kept when it is too long (the start is where an earlier compaction's
 * summary, if any, already stands in for the oldest turns), and nothing from
 * before a fresh session.
 */
export function handoffTranscript(messages: readonly Message[]): string {
  const text = sinceFresh(messages)
    .map(line)
    .filter((entry): entry is string => entry !== null)
    .join('\n\n')
  return text.length > MAX_TRANSCRIPT_CHARS
    ? `…\n${text.slice(text.length - MAX_TRANSCRIPT_CHARS)}`
    : text
}

/** The function the new agent can call to read the earlier chat in full. */
export const HANDOFF_READ_FUNCTION = 'session::messages'

/**
 * The new chat's first message, sent as soon as the chat can: it names the
 * earlier chat (title and session id, so the agent can read it with
 * `session::messages` when the summary is not enough), then the summary,
 * then asks the agent to carry on. The composer shows no headings, so a
 * heading the model wrote anyway becomes a label line; runs of blank lines
 * fold to one. The page may not have loaded a "New session" line far up, so the
 * agent is told about one in any case, and reads the entries that mark it.
 */
export function handoffMessage(
  summary: string,
  from: { title?: string | null; sessionId: string },
): string {
  const body = summary
    .trim()
    .replace(/^#{1,6}[ \t]+(.+?)[ \t]*#*[ \t]*$/gm, (_, heading: string) =>
      /[:?]$/.test(heading) ? heading : `${heading}:`,
    )
    .replace(/\n{3,}/g, '\n\n')
  const title = from.title?.trim()
  const named = title ? ` ${JSON.stringify(title)}` : ''
  const lookup = `${HANDOFF_READ_FUNCTION} ${JSON.stringify({
    session_id: from.sessionId,
    include_custom: true,
    custom_types: ['compaction'],
  })}`
  return [
    `Continuing from an earlier chat${named}. Here is a summary of it:`,
    body,
    `If you need more than this summary, read that chat with ${lookup}. Where a compaction entry there has \`cleared: true\`, nothing above the last such entry is part of this work. Carry on from where it left off.`,
  ].join('\n\n')
}

/**
 * Ask the chat's model for a handoff summary of `messages`. Throws an
 * `Error` whose message the person can read (the dialog shows it beside a
 * Retry): no model, nothing to summarise, a router error, an empty reply.
 */
export async function summarizeForHandoff(
  client: Pick<IiiClient, 'call'>,
  input: {
    sessionId: string
    model: ModelId | null
    messages: readonly Message[]
  },
): Promise<string> {
  if (!input.model) {
    throw new Error(
      'This chat has no model to write the summary. Choose one, then try again.',
    )
  }
  const transcript = handoffTranscript(input.messages)
  if (!transcript.trim()) {
    throw new Error('There is nothing in this chat to summarize yet.')
  }
  const { provider, model } = resolveRunParams(input.model)
  let answer: unknown
  try {
    answer = await client.call(
      'router::complete',
      {
        session_id: `chat-handoff:${input.sessionId}`,
        model,
        provider,
        system_prompt: HANDOFF_SYSTEM_PROMPT,
        messages: [
          {
            role: 'user',
            content: [{ type: 'text', text: transcript }],
            timestamp: Date.now(),
          },
        ],
        max_output_tokens: MAX_SUMMARY_TOKENS,
        metadata: { purpose: 'chat-handoff' },
      },
      { timeoutMs: SUMMARY_TIMEOUT_MS },
    )
  } catch (err) {
    throw new Error(
      `The summary could not be written: ${err instanceof Error ? err.message : String(err)}`,
    )
  }
  const read = readAnswer(answer)
  if ('error' in read) {
    throw new Error(`The summary could not be written: ${read.error}`)
  }
  const summary = read.text.trim()
  if (!summary) throw new Error('The model returned an empty summary.')
  return summary
}
