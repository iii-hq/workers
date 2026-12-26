/**
 * The harness takes any message sent into a chat as the answer to the
 * question iii's own agent has open there, whatever the message says. So while
 * one is open, no message may leave this window by itself.
 */
interface OpenQuestion {
  /** A message sent now would count as its answer. */
  takesMessages: () => boolean
  /** Show it now, whether the person has paused or not. */
  show: () => void
}
const gates = new Map<string, Set<OpenQuestion>>()

export function gateMessages(
  sessionId: string,
  question: OpenQuestion,
): () => void {
  const chat = gates.get(sessionId) ?? new Set()
  gates.set(sessionId, chat.add(question))
  return () => {
    chat.delete(question)
    if (chat.size === 0) gates.delete(sessionId)
  }
}

export function messageWouldAnswer(sessionId: string): boolean {
  return [...(gates.get(sessionId) ?? [])].some((each) => each.takesMessages())
}

/** The person wants to send: what stands in the way has to be seen. */
export function showOpenQuestion(sessionId: string): void {
  for (const each of gates.get(sessionId) ?? []) each.show()
}
