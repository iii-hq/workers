import type { AssistantMessage, Message } from '@/types/chat'

/*
 * What a reply looks like is judged as in T3 Code (packages/shared/src/
 * turnFoldReplies.ts and orchestrationV2Timeline.ts), Copyright (c) 2026 T3
 * Tools Inc., MIT: see ade/NOTICE. When it stays, and the calls, are iii's.
 */

const TABLE = /^\s*\|.+\|\s*$/m
const CODE = /^\s*```/m
const HEADING = /^#{1,6}\s+\S/m
const LIST_ITEM = /^\s*(?:[-*+]|\d+\.)\s+\S/gm

const PROGRESS_NOTE =
  /^(?:now )?(?:let me|i(?:['’]ll| will| am|['’]m) (?:now |going to )?(?:check|read|look|inspect|run|search|edit|update|fix|test|verify|start|open|create|write|build|investigate|fetch|pull|push|commit|wait|watch|review|compare|trace|find|grep|scan|query|continue|proceed|try|clean|kill|stop)|i(?:['’]m| am) (?:now |still |currently )?(?:checking|reading|looking|inspecting|running|searching|editing|updating|fixing|testing|verifying|starting|opening|creating|writing|building|investigating|fetching|pulling|pushing|committing|waiting|watching|reviewing|comparing|tracing|finding|grepping|scanning|querying|continuing|proceeding|trying|cleaning|killing|stopping))\b/i
/** "Let me" also opens answers: "Let me be clear: …". */
const ANSWER_OPENER =
  /^(?:now )?let me\s+(?:just |briefly )?(?:take a (?:moment|second) to )?(?:know|be (?:clear|honest|direct|upfront|explicit)|summari[sz]e|explain|clarify|recap|answer|restate|reiterate)\b/i

/** Shorter ones are words on the way, unless they are a list or code. */
const MIN_ANSWER = 180
/** So much longer than the closing words, a reply isn't said again by them. */
const CLEARLY_LONGER = 1.5

const listItems = (text: string) => text.match(LIST_ITEM)?.length ?? 0

/** "Let me check the tests": a step's words, not an answer. English only. */
export const isProgressNote = (text: string) =>
  !text.includes('\n\n') &&
  !HEADING.test(text) &&
  listItems(text) === 0 &&
  PROGRESS_NOTE.test(text) &&
  !ANSWER_OPENER.test(text)

const isAnswer = (text: string) =>
  !isProgressNote(text) &&
  (text.length >= MIN_ANSWER || CODE.test(text) || listItems(text) > 1)

/**
 * What an agent answered before its closing words, which begin at `end`: "Saved
 * and pushed." after the long reply it saved. Of all replies above it is the
 * last table, and the longest one that is clearly longer than the closing words:
 * neither pushes the other out. However many calls and small notes came after.
 */
export function earlierAnswers(
  turn: readonly Message[],
  end: number,
): AssistantMessage[] {
  const lengthOf = ({ content }: AssistantMessage) => content.trim().length
  const isReply = (message: Message): message is AssistantMessage =>
    message.role === 'assistant'
  const above = turn.slice(0, end).filter(isReply)
  const table = above.filter(({ content }) => TABLE.test(content)).at(-1)
  let longest: AssistantMessage | undefined
  for (const reply of above) {
    if (!isAnswer(reply.content.trim())) continue
    if (!longest || lengthOf(reply) >= lengthOf(longest)) longest = reply
  }
  const closing = turn
    .slice(end)
    .filter(isReply)
    .reduce((sum, reply) => sum + lengthOf(reply), 0)
  if (longest && lengthOf(longest) < closing * CLEARLY_LONGER) {
    longest = undefined
  }
  return above.filter((reply) => reply === table || reply === longest)
}
