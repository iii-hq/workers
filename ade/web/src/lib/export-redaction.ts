/**
 * What an exported transcript may show: the same as the screen. A worker can
 * keep values out of the raw view of its calls and observers (`redactRaw`);
 * an exported file goes through the same functions.
 */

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
  whenUiAssetsSettled,
} from '@/lib/ui-slots'
import type { Message } from '@/types/chat'

export type RedactMessages = (messages: Message[]) => Message[]

/** Waits for the workers' UI: until it is loaded, nobody knows what it hides. */
export async function loadExportRedactor(): Promise<RedactMessages> {
  await whenUiAssetsSettled()
  const calls = functionCallRenderers(getExtRenderers())
  const observers = observerActivityRenderers(getExtObserverActivityRenderers())

  return (messages) => {
    // A notification names its observer; the fire record knows the function.
    const observed = new Map<string, string>()
    for (const message of messages) {
      if (message.role !== 'system' || !message.observer?.function_id) continue
      observed.set(message.observer.observer_id, message.observer.function_id)
    }
    return messages.map((message) => {
      if (message.role === 'function-call') {
        const redact = rawRedactor(calls, message.functionId)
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
