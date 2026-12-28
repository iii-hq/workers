/**
 * Saving what the card holds, up to an answer that is certain. A value is sent
 * once per press of a button: after a lost reply `secrets` is asked whether it
 * arrived, and nothing is sent again.
 */

import {
  failureCode,
  failureText,
  type OnceState,
  onceState,
  refused,
  type SecretIii,
  type SecretTarget,
  type SecretValues,
  saveOnce,
} from '../../lib/secret-ask'

export type OverState = Extract<OnceState, 'expired' | 'forgotten'>

export type SaveResult =
  | { kind: 'saved'; note?: string }
  /** Nothing was saved, as far as anybody can tell: the text goes back. */
  | { kind: 'failed'; text: string; unsure?: boolean }
  /** The request is over in the store, so it can't take a value any more. */
  | { kind: 'over'; state: OverState }
  /** Nobody looks at the card any more. */
  | { kind: 'left' }

const ASK_AGAIN_MS = 3000
const NOT_ARRIVED = 'It did not arrive. Try again.'
export const NOT_SAVED = 'What you typed was not saved.'

const failed = (code: string | undefined): SaveResult => ({ kind: 'failed', text: failureText(code) })

export async function saveForOnce(
  iii: SecretIii,
  target: SecretTarget,
  values: SecretValues,
  card: {
    /** Whether somebody still looks at it. */
    open: () => boolean
    /** Said once while it isn't known whether the value arrived. */
    unsure: () => void
    /** An earlier try whose reply was lost, and that had not arrived when asked. */
    triedBefore: boolean
  },
): Promise<SaveResult> {
  let code: string | undefined
  try {
    await saveOnce(iii, target, values)
    return { kind: 'saved' }
  } catch (error) {
    code = failureCode(error)
  }
  if (refused(code)) return failed(code)
  let state: OnceState | null
  for (;;) {
    try {
      state = await onceState(iii, target.requestId)
      break
    } catch {
      card.unsure()
      await new Promise((resolve) => setTimeout(resolve, ASK_AGAIN_MS))
      if (!card.open()) return { kind: 'left' }
    }
  }
  switch (state) {
    case 'saved':
    case 'used':
      if (code !== 'ONCE_EXISTS') return { kind: 'saved' }
      return {
        kind: 'saved',
        note: card.triedBefore
          ? 'A value had already arrived, from an earlier try or another window. That one counts, not this one.'
          : `Already answered. ${NOT_SAVED}`,
      }
    case 'expired':
    case 'forgotten':
      return { kind: 'over', state }
    case 'unknown':
      return { kind: 'failed', text: NOT_ARRIVED, unsure: true }
    case null:
      return failed('function_not_found')
  }
}
