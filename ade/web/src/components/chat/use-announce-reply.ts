import { useEffect, useRef } from 'react'
import type { AssistantMessage, Message } from '@/types/chat'
import { spokenText } from './spoken-text'

/** The turn's end can overtake its last words on their way here. */
const LAST_WORDS_MS = 400

interface Turn {
  chat: string
  /** The message up to which everything was there before it: never said. */
  before: string | undefined
  ended: boolean
}

/** A command, such as `/compact`, can stand in the middle of an answer. */
const isQuestion = (one: Message) => one.role === 'user' && !one.command

const beforeLast = (
  messages: readonly Message[],
  isIt: (one: Message) => boolean,
) => messages.slice(0, Math.max(messages.map(isIt).lastIndexOf(true), 0))

const after = (messages: readonly Message[], id: string | undefined) =>
  messages.slice(messages.findIndex((one) => one.id === id) + 1)

/**
 * The answer a turn ended with. A queued message or a marker can stand after it
 * by then; after a call, a thought or a failure there is none.
 */
function finalReply(messages: readonly Message[]): AssistantMessage | null {
  for (const message of [...messages].reverse()) {
    if (message.role === 'assistant') {
      const cut =
        message.stopReason === 'aborted' || message.stopReason === 'error'
      return cut ? null : message
    }
    const comesAfter =
      message.role === 'user' ||
      (message.role === 'system' && message.kind !== 'turn-failure')
    if (!comesAfter) return null
  }
  return null
}

function speak(
  reply: AssistantMessage | null,
  agentName: string,
  announce: (text: string) => void,
) {
  if (!reply) return
  const text =
    spokenText(reply.content) || (reply.pictures?.length ? 'Picture.' : '')
  if (text) announce(`${reply.agent || agentName}: ${text}`)
}

/**
 * Says a finished answer to a screen reader, once: the list itself is quiet
 * while it is written, because word by word nobody can follow it. What failed
 * or was stopped isn't said as an answer.
 */
export function useAnnounceReply({
  chat,
  loaded,
  working,
  failed,
  messages,
  agentName = 'Agent',
  announce,
}: {
  chat: string
  /** Its messages are here: until then nothing tells an old one from a new. */
  loaded: boolean
  /** A turn is running in this chat. */
  working: boolean
  /** It has failed, or somebody has pressed Stop. */
  failed: boolean
  messages: readonly Message[]
  agentName?: string
  announce: (text: string) => void
}): void {
  const turn = useRef<Turn | null>(null)
  /** The chat that was seen at rest: what is new after that is this turn's. */
  const rested = useRef<string | null>(null)
  const newest = useRef({ messages, agentName, announce })
  useEffect(() => {
    newest.current = { messages, agentName, announce }
  }, [messages, agentName, announce])

  useEffect(() => {
    if (!loaded) {
      rested.current = null
      return
    }
    if (failed || turn.current?.chat !== chat) turn.current = null
    const say = () => {
      const before = turn.current?.before
      turn.current = null
      const { messages, agentName, announce } = newest.current
      speak(finalReply(after(messages, before)), agentName, announce)
    }
    if (working && !failed) {
      // The next turn has started before the wait was over.
      if (turn.current?.ended) say()
      if (turn.current) return
      const { messages } = newest.current
      // Opened during the turn, what came after the last word of the person is
      // new. A command counts here: an old answer is worse than none.
      const old =
        rested.current === chat
          ? messages
          : beforeLast(messages, (one) => one.role === 'user')
      // By an answer, because a question changes its id once it is stored.
      // Without one, older messages can still land before the first.
      const answers = old.filter((one) => one.role === 'assistant')
      const before = (answers.at(-1) ?? messages.at(0))?.id
      turn.current = { chat, before, ended: false }
      return
    }
    if (!working) rested.current = chat
    if (!turn.current) return
    turn.current.ended = true
    const timer = window.setTimeout(say, LAST_WORDS_MS)
    return () => window.clearTimeout(timer)
  }, [chat, loaded, working, failed])

  // A queued message starts the next turn without a rest between the two. Its
  // answer has begun, so the one before the question is finished; the flags of
  // a message don't tell, they stay as they are until the last turn's end.
  useEffect(() => {
    const running = turn.current
    const newest = messages.at(-1)?.role
    if (!running || running.ended) return
    if (newest === 'user' || newest === 'system') return
    const reply = finalReply(
      beforeLast(after(messages, running.before), isQuestion),
    )
    if (reply?.stopReason !== 'end') return
    speak(reply, agentName, announce)
    running.before = reply.id
  }, [messages, agentName, announce])
}
