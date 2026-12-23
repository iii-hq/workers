/**
 * Giving an agent production takes two calls: the first changes nothing and
 * answers with a word that is good once, for a minute, on this connection; the
 * second brings it back, and only then may the agent act there. A person holds
 * one button for both.
 */
import { type Json, obj, str } from './api'

/** What came of it. `refused`: production wasn't given, and `answer` is what the first call said. */
export interface Asked {
  answer: Json | null
  refused: unknown
}

/** Asks for a reach with `call`, and confirms it when it is production. Any other reach takes one call, and so does a worker that asks for no word. */
export async function askReach(call: (payload: Json) => Promise<unknown>, payload: Json): Promise<Asked> {
  const answer = obj(await call(payload))
  const confirm = payload.reach === 'production' ? str(answer?.confirm) : null
  if (!confirm) return { answer, refused: null }
  try {
    const given = obj(await call({ ...payload, confirm }))
    // A second word instead of the reach is no yes: it isn't asked for ever.
    return given && !str(given.confirm)
      ? { answer: given, refused: null }
      : { answer, refused: new Error('the worker didn’t take the confirmation') }
  } catch (refused) {
    return { answer, refused }
  }
}
