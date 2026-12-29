/** What the window can write, and what it sends for it. */
import type { ExtensionIii } from '@iii-dev/console-ui'
import type { Kind } from '../live'
import { CHAT, TITLE } from '../rules'

/** The kinds of this worker that nobody has a page for, in the order people look for them. */
export const EVERYDAY = ['email', 'message', 'invitation', 'ticket', 'release-notes']

export interface Choice {
  id: string
  label: string
}

/** The everyday kinds, then those other workers bring. Titles have no text to start from here. */
export function choices(kinds: readonly Kind[]): { everyday: Choice[]; more: Choice[] } {
  const running = kinds.filter(({ id, running }) => running && id !== TITLE && id !== CHAT)
  const everyday = EVERYDAY.flatMap((id) => running.filter((kind) => kind.id === id))
  const more = running.filter(({ id }) => !EVERYDAY.includes(id)).sort((a, b) => a.label.localeCompare(b.label))
  const choice = ({ id, label }: Kind): Choice => ({ id, label })
  return { everyday: everyday.map(choice), more: more.map(choice) }
}

export interface Request {
  kind: string
  /** What the person wants to say. */
  note: string
  /** Somebody else's text that this one answers. */
  answering: string
  scope?: string
}

export interface Revision {
  previous: string
  change: 'shorter' | 'again'
}

export interface Draft {
  text: string
  /** Who wrote it, as `provider::model`. */
  model: string
}

/** Two people's words never share a field: only `my_words` is the person's own. */
export function materialOf({ note, answering }: Pick<Request, 'note' | 'answering'>): string {
  const theirs = answering.trim()
  return JSON.stringify({ ...(theirs ? { answering: theirs } : {}), my_words: note.trim() })
}

/** The worker ends by itself within 105 seconds. */
const TIMEOUT = { timeoutMs: 120_000 }

export function write(iii: Pick<ExtensionIii, 'call'>, request: Request, revision?: Revision): Promise<Draft> {
  const scope = request.scope ? { scope: [request.scope] } : {}
  return iii.call<Draft>(
    'writing::draft',
    { kind: request.kind, text: materialOf(request), ...scope, ...revision },
    TIMEOUT,
  )
}
