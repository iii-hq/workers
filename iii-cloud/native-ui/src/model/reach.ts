/**
 * Giving an agent production takes two calls. The first changes nothing: it
 * answers with a word that is good once, for a minute, on this connection.
 * Whichever call that was, a hand-off's start or its reach, the word goes back
 * with its reach, and only then may the agent act there. A person holds one
 * button for both.
 */
import { type Json, obj, str } from './api'
import { Refusal } from './words'

/** What came of it. `refused`: production wasn't given, and `answer` is what the first call said. */
export interface Asked {
  answer: Json | null
  refused: unknown
}

/** Brings the word of an answer back, where production was asked for. An answer without one says itself how far it goes. */
export async function giveProduction(answer: Json | null, back: (payload: Json) => Promise<unknown>): Promise<Asked> {
  const confirm = str(answer?.confirm)
  if (!confirm) return { answer, refused: null }
  try {
    const handoff_id = str(answer?.id) ?? str(answer?.handoff_id)
    const given = obj(await back({ handoff_id, reach: 'production', confirm }))
    return given?.reach === 'production'
      ? { answer: given, refused: null }
      : { answer, refused: new Refusal('NOT_GIVEN', 'the worker didn’t take the confirmation') }
  } catch (refused) {
    return { answer, refused }
  }
}
