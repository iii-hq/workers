import { errorMessage } from '@iii-dev/console-ui/format'

/** Nobody is signed in here with the account that a team asks for. */
export const needsSignIn = (error: unknown) => errorMessage(error).includes('SIGN_IN_REQUIRED')

/** What went wrong in the words a person reads: the code in front of it is for programs. */
export function say(error: unknown): string {
  const words = errorMessage(error).replace(/^(?:remote error \()?[A-Z][A-Z0-9_]+\)?: /, '')
  return words.charAt(0).toUpperCase() + words.slice(1)
}
