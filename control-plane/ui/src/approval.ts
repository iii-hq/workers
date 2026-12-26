/** What an approval would do, said before anyone approves it: in the machine's words, or the function with what it is called with. */

import { isTerminalWait } from './company'
import { deletesItem, type Group } from './confirm'
import { rowKindOf } from './model-work'
import type { ActivitySummary, AttentionAction, AttentionItem, PreviewItem, Sends } from './types'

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
/** No chat has it: the list of all it would touch opens in the row. */
export const SEE_LIST: AttentionAction = { ...SEE_ALL, id: 'see_list' }
/** Where a sending goes, and its whole message: open in the row too. */
export const SEE_DETAILS: AttentionAction = { ...SEE_LIST, label: 'Details' }

/** One line for each change of a sending, as the machine writes them for a channel: "Adds the comma · brindes.py · Not tested". */
export function sendLines(sends: Sends): string[] {
  const tested = ({ tested, with: how }: Sends['changes'][number]) => {
    if (tested === 'no') return 'Not tested'
    if (tested !== 'said') return null
    if (!how) return 'Tested, the agent says'
    return how === 'run' ? 'Tested when it runs here' : `Tested with ${how}, the agent says`
  }
  const lines = sends.changes.map((c) => {
    const what = c.what ?? (sends.changes.length > 1 ? 'Also changes, with no word of the agent' : null)
    return [what, c.files.map((f) => f.file).join(', '), tested(c)].filter(Boolean).join(' · ')
  })
  const more = sends.more_files ?? 0
  return more > 0 ? [...lines, `${more} more ${more === 1 ? 'file' : 'files'}`] : lines
}

/** An agent asked for a command of the control plane. Its activity is the first thing the command would touch, not who asks. */
const isCommand = (item: Pick<AttentionItem, 'source' | 'subject'>): boolean => item.source === 'control-plane' && item.subject?.type === 'command'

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
export const askedBy = (item: Pick<AttentionItem, 'call' | 'source' | 'subject'>, name: string): string => item.call?.asked_by || (isCommand(item) ? 'An agent' : name)

/** The machine never says what an agent asks in its terminal: only its pane shows it, so there is nothing to say yes to from here. */
const PANE: AttentionAction = { id: 'open_pane', label: 'Open pane', open: { page_id: 'tmux' } }

const OPEN_CHAT: AttentionAction = { id: 'open_chat', label: 'Open chat' }

/** The chat has the whole call: the way there is beside Approve when the call does more than the words say, and in its place when only a name is known. What is answered nowhere else, as a message another session sent, has only that way. */
export function answersOf(item: AttentionItem): AttentionAction[] {
  if (isTerminalWait(item)) return [item.actions.find((a) => a.open) ?? PANE]
  if (item.kind === 'action_required' && item.activity_kind === 'agent.session' && item.actions.length === 0) return [OPEN_CHAT]
  const ask = askOf(item)
  if (ask?.blind) return [OPEN_CHAT, ...item.actions.filter((a) => a.id !== 'approve')]
  const more = item.asked?.sends ? SEE_DETAILS : !item.call?.cut ? null : ask ? SEE_ALL : isCommand(item) ? SEE_LIST : null
  return more ? item.actions.flatMap((a) => (a.id === 'approve' ? [a, more] : [a])) : item.actions
}

/** All a command would touch, as the confirmation lists it, each with its project. */
export function commandGroup(action: string, items: readonly PreviewItem[], projectName: (id: string | null) => string | null): Group {
  return {
    key: 'all', effect: 'stop', n: items.length, word: `will ${action.replace('_', ' ')}`, port: null,
    items: items.map((i) => {
      const kind = rowKindOf({ kind: i.kind ?? '' } as ActivitySummary, null)
      const project = projectName(i.project_id ?? null) ?? 'No project'
      return { id: i.activity_id, name: i.name || i.label || 'Activity', kind, note: deletesItem(i, action, kind) ? `${project} · won't run again` : project, port: null }
    }),
  }
}

/** In one line of text, for a list of what was answered. */
export function askLine(item: AttentionItem): string | null {
  const ask = askOf(item)
  if (!ask) return null
  return item.call?.words ?? [ask.fn, ask.args].filter(Boolean).join(' · ')
}
