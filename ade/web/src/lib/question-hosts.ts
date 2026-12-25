/**
 * The questions some chat's composer takes the answer to right now. A card in
 * the transcript asks (`host.chat.answersQuestions`): for one of these it is a
 * record; for any other (a permission request, a read-only transcript, a
 * question the harness lost or that can't be read) it takes the answer itself.
 */
interface Offer {
  sessionId: string
  questionIds: ReadonlySet<string>
}
const offers = new Set<Offer>()
const listeners = new Set<() => void>()

function emit(): void {
  for (const listener of [...listeners]) listener()
}

/** A chat's composer takes these answers from now on; returns its end. */
export function offerAnswers(
  sessionId: string,
  questionIds: Iterable<string>,
): () => void {
  const offer = { sessionId, questionIds: new Set(questionIds) }
  offers.add(offer)
  emit()
  return () => {
    offers.delete(offer)
    emit()
  }
}

export const answersQuestions = {
  takes: (sessionId: string, questionId: string): boolean =>
    [...offers].some(
      (offer) =>
        offer.sessionId === sessionId && offer.questionIds.has(questionId),
    ),
  subscribe: (onChange: () => void): (() => void) => {
    listeners.add(onChange)
    return () => {
      listeners.delete(onChange)
    }
  },
}
