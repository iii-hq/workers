import { isErrorOutput } from '@/components/function-call/FunctionCallCard'
import type { FunctionCallMessage, Message, SystemMessage } from '@/types/chat'

/** One step of the agent's execution list (`harness::status` → `todo`). */
export interface ChecklistItem {
  label: string
  status: 'pending' | 'in_progress' | 'completed'
  group?: string
  detail?: string
}

export interface Checklist {
  items: ChecklistItem[]
}

export interface ChecklistGroup {
  /** Absent for the steps the agent gave no group. */
  name?: string
  items: ChecklistItem[]
  completed: number
  total: number
}

/** The function id and the native `__` wire name, as `HIDDEN_FUNCTION_IDS`
 *  spells `harness::set-description`; the entry mapper already resolves an
 *  `agent_call` wrapper to its target. */
const TODO_IDS: ReadonlySet<string> = new Set([
  'harness::todo',
  'harness__todo',
])

export function isTodoCall(message: Message): message is FunctionCallMessage {
  return message.role === 'function-call' && TODO_IDS.has(message.functionId)
}

/** Changes whenever a todo call lands or settles, so the view refetches. */
export function checklistRefreshKey(messages: Message[]): string {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i] as Message
    if (isTodoCall(m)) return `${m.id}:${m.running ? 'running' : 'done'}`
  }
  return ''
}

export function checklistProgress(list: Checklist): {
  total: number
  completed: number
  current: ChecklistItem | null
  groups: ChecklistGroup[]
} {
  const groups = new Map<string | undefined, ChecklistGroup>()
  for (const item of list.items) {
    let group = groups.get(item.group)
    if (!group) {
      group = { name: item.group, items: [], completed: 0, total: 0 }
      groups.set(item.group, group)
    }
    group.items.push(item)
    group.total++
    if (item.status === 'completed') group.completed++
  }
  return {
    total: list.items.length,
    completed: list.items.filter((i) => i.status === 'completed').length,
    current:
      list.items.find((i) => i.status === 'in_progress') ??
      list.items.find((i) => i.status === 'pending') ??
      null,
    groups: [...groups.values()],
  }
}

/** A call that set nothing. An unloaded row has no output to read, only the
 *  error flag its elided result kept. */
function failedCall(call: FunctionCallMessage): boolean {
  return call.failed === true || isErrorOutput(call.output)
}

/** A row the person wrote: not a wake, an observer's or spawn task, a
 *  validation nudge or a console command (the variants `Message.tsx` draws
 *  apart from a typed message). */
function isPersonMessage(m: Message): boolean {
  return (
    m.role === 'user' &&
    !m.notification &&
    !m.reaction &&
    !m.spawn &&
    !m.validation &&
    !m.command
  )
}

/** A finished list stays pinned until the person writes again. Judged by
 *  transcript order: browser and harness clocks can disagree. */
export function checklistShown(
  list: Checklist | null,
  messages: Message[],
): boolean {
  if (!list) return false
  if (list.items.some((i) => i.status !== 'completed')) return true
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i] as Message
    if (isPersonMessage(m)) return false
    if (isTodoCall(m) && !failedCall(m)) return true
  }
  return false
}

function noticeText(calls: FunctionCallMessage[], started: boolean): string {
  const verb = started ? 'started' : 'updated'
  const items = calls
    .map((c) => (c.input as { items?: unknown } | undefined)?.items)
    .reverse()
    .find(Array.isArray)
  if (!items) return `Checklist ${verb}`
  if (items.length === 0) return 'Checklist cleared'
  return `Checklist ${verb} · ${items.length} ${items.length === 1 ? 'step' : 'steps'}`
}

/**
 * The transcript without `harness::todo` rows (the strip above the composer
 * shows the list): per stretch between two user messages, one notice where
 * the first todo call stood. A call that failed set nothing, so it neither
 * names the count nor earns a notice on its own.
 */
export function withChecklistMarkers(messages: Message[]): Message[] {
  if (!messages.some(isTodoCall)) return messages
  const out: Message[] = []
  let listSeen = false
  let calls: FunctionCallMessage[] = []
  let markerAt = -1
  const closeSegment = () => {
    if (markerAt < 0) return
    const valid = calls.filter((c) => !failedCall(c))
    if (valid.length === 0) {
      out.splice(markerAt, 1)
    } else {
      const first = calls[0] as FunctionCallMessage
      const notice: SystemMessage = {
        id: `${first.id}:checklist`,
        role: 'system',
        kind: 'notice',
        tone: 'info',
        content: noticeText(valid, !listSeen),
        createdAt: first.createdAt,
      }
      out[markerAt] = notice
      listSeen = true
    }
    calls = []
    markerAt = -1
  }
  for (const m of messages) {
    if (m.role === 'user') closeSegment()
    if (!isTodoCall(m)) {
      out.push(m)
      continue
    }
    if (markerAt < 0) {
      markerAt = out.length
      out.push(m)
    }
    calls.push(m)
  }
  closeSegment()
  return out
}
