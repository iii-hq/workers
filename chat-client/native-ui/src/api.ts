import { createSignal, type IiiError, iii } from '@iii-dev/native-ui'
import type { ChatEvent } from '../../ui/src/api'

export type * from '../../ui/src/api'
export { inside, inTheList, lockedWords, onlyLooks, touches } from '../../ui/src/api'

/** What the engine or the app says when nobody answered, and what that is for a person. */
const NOBODY: readonly [RegExp, string][] = [
  [/^(?:remote error \()?(function_not_found|invocation_stopped)\b/i, 'The chat on this machine is not running.'],
  [/^(?:remote error \()?(not_connected|connection_lost)\b/i, 'Your machine cannot be reached now.'],
  [/^(?:remote error \()?(invocation_)?timeout\b/i, 'The chat does not answer now.'],
]
const silence = (error: unknown): string | null => {
  const { code = '', message = '' } = (error ?? {}) as Partial<IiiError>
  return NOBODY.find(([is]) => is.test(code) || is.test(message))?.[1] ?? null
}

/** Why the worker did not answer the last time, in words. Null: it did. */
export const [silent, setSilent] = createSignal<string | null>(null)

/** Calls a function of the worker, `message::send` for `chat-client::message::send`. */
export async function call<T>(name: string, payload: object = {}, timeoutMs = 30_000): Promise<T> {
  try {
    const answer = await iii.call(`chat-client::${name}`, payload as never, { timeoutMs })
    setSilent(null)
    return answer as T
  } catch (error) {
    setSilent(silence(error))
    throw error
  }
}

/** What went wrong in the words a person reads: the code in front of it is for programs. */
export function say(error: unknown): string {
  const nobody = silence(error)
  if (nobody) return nobody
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

const going = new Set<string>()

/**
 * Does it, and says what went wrong. True when it worked. With a `key`, a second press while the first is on its way
 * does nothing.
 */
export async function act(what: () => Promise<unknown>, key?: string): Promise<boolean> {
  if (key && going.has(key)) return false
  if (key) going.add(key)
  try {
    await what()
    return true
  } catch (error) {
    iii.ui.toast(say(error), 'error')
    return false
  } finally {
    if (key) going.delete(key)
  }
}

type Hear = (event: ChatEvent) => void
const hearing = new Set<Hear>()

/** Everything the worker says, once for the whole app. */
export const heard = (event: ChatEvent) => {
  setSilent(null)
  for (const hear of [...hearing]) hear(event)
}

export function hear(on: Hear): () => void {
  hearing.add(on)
  return () => hearing.delete(on)
}
