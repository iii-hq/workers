/** What an approval would do, said before anyone approves it: in the machine's words, or the function with what it is called with. */

import type { AttentionAction, AttentionItem } from './types'

export interface Ask {
  /** "delete loja-api/testes/dist, with everything in it": what follows "wants to". */
  words: string | null
  /** The function, when the machine has no words for it. */
  fn: string | null
  /** What it is called with: "path: dist, recursive: true". */
  args: string | null
  /** Only the function's name is known: that is not enough to say yes to. */
  blind: boolean
}

export const SEE_ALL: AttentionAction = { id: 'open_chat', label: 'See all of it', style: 'ghost' }

const text = (value: unknown): string => (typeof value === 'string' ? value : JSON.stringify(value))

/** `{"path":"dist","recursive":true}` as "path: dist, recursive: true". What is cut, or not an object, stays as it came. */
export function argsText(args: string): string {
  try {
    const value: unknown = JSON.parse(args)
    if (value == null || typeof value !== 'object' || Array.isArray(value)) return text(value)
    return Object.entries(value).map(([k, v]) => `${k}: ${text(v)}`).join(', ') || 'no arguments'
  } catch {
    return args
  }
}

/** Null when the item is not an agent's call: what the control plane itself asks says it in its own title. */
export function askOf(item: Pick<AttentionItem, 'kind' | 'call' | 'subject'>): Ask | null {
  if (item.kind !== 'approval') return null
  const { call } = item
  const fn = call?.function_id ?? (item.subject?.type === 'function_id' ? item.subject.value : null)
  if (!fn) return null
  if (call?.words) return { words: call.words.charAt(0).toLowerCase() + call.words.slice(1), fn: null, args: null, blind: false }
  return { words: null, fn, args: call?.arguments ? argsText(call.arguments) : null, blind: !call?.arguments }
}

/** What to call who asks. A session without a name yet gives way to the work's own. */
export const askedBy = (item: Pick<AttentionItem, 'call'>, name: string): string => item.call?.asked_by || name

/** The chat has the whole call: the way there is beside Approve when the call does more than the words say, and in its place when only a name is known. */
export function answersOf(item: AttentionItem): AttentionAction[] {
  const ask = askOf(item)
  if (ask?.blind) return [{ id: 'open_chat', label: 'Open chat' }, ...item.actions.filter((a) => a.id !== 'approve')]
  if (!ask || !item.call?.cut) return item.actions
  return item.actions.flatMap((a) => (a.id === 'approve' ? [a, SEE_ALL] : [a]))
}

/** In one line of text, for a list of what was answered. */
export function askLine(item: AttentionItem): string | null {
  const ask = askOf(item)
  if (!ask) return null
  return item.call?.words ?? [ask.fn, ask.args].filter(Boolean).join(' · ')
}
