import { useSyncExternalStore } from 'react'
import { resolveRegistrations } from '@/components/chat/MessageList'
import {
  functionCallRenderers,
  rawRedactor,
} from '@/components/function-call/renderer-registry'
import { parseNotification } from '@/components/observer-activity/model'
import {
  observerActivityRawRedactor,
  observerActivityRenderers,
} from '@/components/observer-activity/renderer-registry'
import type { Conversation, Message } from '@/types/chat'
import { copyTextWhenReady } from './clipboard'
import {
  downloadConversationAsMarkdown,
  exportAsMarkdown,
  formatJson,
  type RedactMessages,
} from './export-session'
import { downloadConversationWithSubagents } from './export-session-full'
import {
  getExtObserverActivityRenderers,
  getExtRenderers,
  getFailedWorkers,
  getUiAssetsDisabled,
  getWorkerPagesOff,
  WorkerPagesMissingError,
  whenUiAssetsSettled,
} from './ui-slots'

export type ChatExport = 'copy' | 'download' | 'download-with-subagents'

/** How the last export ended, for the notice over the page. */
export interface ExportNotice {
  seq: number
  text: string
}

// Outside of the menu: it can close while a long chat is still being read.
const running = new Set<string>()
let notice: ExportNotice | null = null
/** A text the browser refused, for the next try: that click comes in time. */
let refused: {
  id: string
  updatedAt: number
  text: string
  caution: string
  /** What the workers' pages said when it was written. */
  said: readonly unknown[]
} | null = null

const saidNow = (): readonly unknown[] => [
  getExtRenderers(),
  getExtObserverActivityRenderers(),
  cautionNow(),
]
const listeners = new Set<() => void>()

const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
const changed = () => {
  for (const listener of [...listeners]) listener()
}
const keyOf = (id: string, what: ChatExport) => `${what} ${id}`

export function useExportRunning(id: string, what: ChatExport): boolean {
  return useSyncExternalStore(
    subscribe,
    () => running.has(keyOf(id, what)),
    () => false,
  )
}

export function useExportNotice(): ExportNotice | null {
  return useSyncExternalStore(
    subscribe,
    () => notice,
    () => null,
  )
}

export function dismissExportNotice(): void {
  notice = null
  changed()
}

const LEFT_OUT = '(left out: a worker’s page didn’t load)'

/** What workers keep out of the raw view of their calls and observers. Where a
 *  worker's page is missing, everything it could have had a word in. */
function redactMessages(messages: Message[]): Message[] {
  const injected = getExtRenderers()
  const calls = functionCallRenderers(injected)
  const observers = observerActivityRenderers(getExtObserverActivityRenderers())
  // Nothing says which functions a missing page speaks for. Those of a page
  // that is there aren't among them.
  const isOnePageMissing = getFailedWorkers().length > 0
  const callsOfPages = calls.slice(0, injected.length)
  const isUnclaimed = (
    renderers: readonly { isMatch: (functionId: string) => boolean }[],
    functionId: string,
  ) =>
    isOnePageMissing &&
    !renderers.some((renderer) => renderer.isMatch(functionId))
  // Most workers hide nothing here: then nobody has to look for the observers.
  const registrations =
    isOnePageMissing || observers.some((renderer) => renderer.redactRaw)
      ? resolveRegistrations(messages)
      : null
  // The records of an observer's fires name its function too.
  const observed = new Map<string, string>()
  for (const message of messages) {
    if (message.role !== 'system' || !message.observer) continue
    const functionId = registrations?.get(message.id)?.activity.functionId
    if (functionId) observed.set(message.observer.observer_id, functionId)
  }
  return messages.map((message) => {
    if (message.role === 'function-call') {
      const redact = rawRedactor(calls, message.functionId)
      if (!redact) {
        if (!isUnclaimed(callsOfPages, message.functionId)) return message
        return {
          ...message,
          input: LEFT_OUT,
          output: message.output === undefined ? undefined : LEFT_OUT,
        }
      }
      return {
        ...message,
        input: redact(message.input),
        output:
          message.output === undefined ? undefined : redact(message.output),
      }
    }
    if (message.role === 'user' && message.notification) {
      const functionId =
        registrations?.get(message.id)?.activity.functionId ??
        observed.get(message.observerId ?? '')
      const parsed = parseNotification(message.content)
      const name = parsed?.name ? `${parsed.name}: ` : ''
      // The record that names the observed function comes after its event, and
      // can be missing: then nobody can say what a worker would keep out. An
      // event can be plain or cut text too. Without the envelope it is the
      // report of a sub-agent.
      const isEvent = message.content.startsWith('[notification]')
      if (!functionId && registrations && isEvent) {
        return {
          ...message,
          content: `[notification] ${name}(left out: this chat doesn’t say yet what sent it)`,
        }
      }
      const redact =
        functionId && observerActivityRawRedactor(observers, functionId)
      if (!redact) {
        if (!functionId || !isUnclaimed(observers, functionId)) return message
        return { ...message, content: `[notification] ${name}${LEFT_OUT}` }
      }
      const shown = redact(parsed ? parsed.payload : message.content)
      const text = typeof shown === 'string' ? shown : formatJson(shown)
      return {
        ...message,
        content: parsed ? `[notification] ${name}${text}` : text,
      }
    }
    return message
  })
}

/** After this long the workers' pages aren't coming, and nothing is written. */
const WORKER_PAGES_TIMEOUT_MS = 30_000

/** What to say with an export that a worker had no word in: its page tells what
 *  stays out of a view, and in this tab it isn't there. */
function cautionNow(): string {
  if (getWorkerPagesOff() || getUiAssetsDisabled()) {
    return ' Worker pages are off for this engine, so it can hold values a worker would hide.'
  }
  const failed = getFailedWorkers()
  return failed.length > 0
    ? ` The page of ${failed.join(', ')} didn’t load, so values it might hide are left out. Reload the page and try again to have them.`
    : ''
}

async function run(what: ChatExport, conversation: Conversation) {
  // Before a worker's page is loaded nobody knows what it keeps out.
  let caution = ''
  let said: readonly unknown[] = []
  const redact = async (): Promise<RedactMessages> => {
    await whenUiAssetsSettled(WORKER_PAGES_TIMEOUT_MS)
    caution = cautionNow()
    said = saidNow()
    return redactMessages
  }
  if (what === 'download') {
    await downloadConversationAsMarkdown(conversation, await redact())
    return `Chat downloaded.${caution}`
  }
  if (what === 'download-with-subagents') {
    const whole = await downloadConversationWithSubagents(
      conversation,
      await redact(),
    )
    return (
      (whole
        ? 'Chat downloaded with its sub-agents.'
        : 'Downloaded, but some sub-agents are missing.') + caution
    )
  }
  const { id, updatedAt } = conversation
  const kept =
    refused?.id === id &&
    refused.updatedAt === updatedAt &&
    saidNow().every((one, index) => one === refused?.said[index])
      ? refused
      : null
  refused = null
  if (kept) {
    caution = kept.caution
    said = kept.said
  }
  const text =
    kept === null
      ? redact().then((known) => exportAsMarkdown(conversation, known))
      : Promise.resolve(kept.text)
  // Not after an await: the browser asks for the click.
  if (!(await copyTextWhenReady(text))) {
    refused = { id, updatedAt, text: await text, caution, said }
    throw new Error('The browser refused the clipboard.')
  }
  return `Chat copied.${caution}`
}

/** Copies or saves a whole chat. Never rejects: the notice says how it went. */
export async function exportChat(
  what: ChatExport,
  conversation: Conversation,
): Promise<void> {
  const key = keyOf(conversation.id, what)
  if (running.has(key)) return
  running.add(key)
  changed()
  let text: string
  try {
    text = await run(what, conversation)
  } catch (error) {
    console.error('[export] failed', error)
    if (error instanceof WorkerPagesMissingError) {
      text =
        'Nothing was exported: the workers’ pages didn’t load, and they say what to leave out. Reload the page and try again.'
    } else {
      text =
        what === 'copy'
          ? 'The chat could not be copied. Try again.'
          : 'The chat could not be downloaded. Try again.'
    }
  }
  running.delete(key)
  notice = { seq: (notice?.seq ?? 0) + 1, text }
  changed()
}
