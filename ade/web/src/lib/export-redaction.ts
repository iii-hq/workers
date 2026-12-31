/**
 * What an exported transcript may show: the same as the screen. A worker can
 * keep values out of the raw view of its calls and observers (`redactRaw`);
 * an exported file goes through the same functions.
 */

import { OBSERVE_FUNCTION_ID } from '@/components/function-call/observe-title'
import {
  functionCallRenderers,
  rawRedactor,
} from '@/components/function-call/renderer-registry'
import { parseNotification } from '@/components/observer-activity/model'
import {
  observerActivityRawRedactor,
  observerActivityRenderers,
} from '@/components/observer-activity/renderer-registry'
import {
  getExtObserverActivityRenderers,
  getExtRenderers,
  whenWorkerUiLoaded,
} from '@/lib/ui-slots'
import type { FunctionCallMessage, Message } from '@/types/chat'

export type RedactMessages = (messages: Message[]) => Message[]

/**
 * Waits for the workers' UI, and rejects without all of it: until a worker's
 * page is loaded, nobody knows what it hides.
 */
export async function loadExportRedactor(): Promise<RedactMessages> {
  await whenWorkerUiLoaded()
  const calls = functionCallRenderers(getExtRenderers())
  const observers = observerActivityRenderers(getExtObserverActivityRenderers())

  /** An observe call holds what the observed function's worker hides too. */
  const callRedactor = (message: FunctionCallMessage) => {
    const own = rawRedactor(calls, message.functionId)
    if (message.functionId !== OBSERVE_FUNCTION_ID) return own
    const { input } = message
    const functionId =
      input && typeof input === 'object' && 'function_id' in input
        ? input.function_id
        : undefined
    const observed =
      typeof functionId === 'string'
        ? observerActivityRawRedactor(observers, functionId)
        : undefined
    if (!own || !observed) return own ?? observed
    return (value: unknown) => observed(own(value))
  }

  return (messages) => {
    // A notification names its observer; the fire record knows the function.
    const observed = new Map<string, string>()
    for (const message of messages) {
      if (message.role !== 'system' || !message.observer?.function_id) continue
      observed.set(message.observer.observer_id, message.observer.function_id)
    }
    return messages.map((message) => {
      if (message.role === 'function-call') {
        const redact = callRedactor(message)
        if (!redact) return message
        return {
          ...message,
          input: redact(message.input),
          ...(message.output === undefined
            ? {}
            : { output: redact(message.output) }),
        }
      }
      if (message.role === 'user' && message.notification) {
        const functionId = observed.get(message.observerId ?? '')
        const redact =
          functionId && observerActivityRawRedactor(observers, functionId)
        const parsed = redact && parseNotification(message.content)
        if (!parsed) return message
        const name = parsed.name ? `${parsed.name}: ` : ''
        const payload = JSON.stringify(redact(parsed.payload))
        return { ...message, content: `[notification] ${name}${payload}` }
      }
      return message
    })
  }
}
