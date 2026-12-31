import { type IiiError, iii } from '@iii-dev/native-ui'
import type { ChatEvent } from '../../ui/src/api'

export type * from '../../ui/src/api'
export { inside, inTheList, lockedWords, onlyLooks, touches } from '../../ui/src/api'

/** Calls a function of the worker, `message::send` for `chat-client::message::send`. */
export async function call<T>(name: string, payload: object = {}, timeoutMs = 30_000): Promise<T> {
  return (await iii.call(`chat-client::${name}`, payload as never, { timeoutMs })) as T
}

/** What went wrong in the words a person reads: the code in front of it is for programs. */
export function say(error: unknown): string {
  const words = ((error as IiiError | undefined)?.message ?? '').replace(
    /^(?:remote error \()?[A-Z][A-Z0-9_]+\)?: /,
    '',
  )
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : 'Something went wrong. Try again.'
}

/** Whether the worker said this one. The engine passes on its words, and the code before them. */
export const isError = (error: unknown, code: string): boolean => {
  const { code: named, message = '' } = (error ?? {}) as Partial<IiiError>
  return named === code || new RegExp(`^(?:remote error \\()?${code}\\b`).test(message)
}

/** Does it, and says what went wrong. True when it worked. */
export async function act(what: () => Promise<unknown>): Promise<boolean> {
  try {
    await what()
    return true
  } catch (error) {
    iii.ui.toast(say(error), 'error')
    return false
  }
}

type Hear = (event: ChatEvent) => void
const hearing = new Set<Hear>()

/** Everything the worker says, once for the whole app. */
export const heard = (event: ChatEvent) => {
  for (const hear of [...hearing]) hear(event)
}

export function hear(on: Hear): () => void {
  hearing.add(on)
  return () => hearing.delete(on)
}
