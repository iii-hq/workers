/** What the window can write, and what it sends for it. */
import type { ExtensionIii } from '@iii-dev/console-ui'
import type { Kind } from '../writing/live'

/** The kinds nobody has a page for, in the order people look for them. All
    others have a Generate where they are used. */
const EVERYDAY = ['email', 'message', 'invitation', 'ticket', 'release-notes']

export interface Choice {
  id: string
  label: string
}

export function choices(kinds: readonly Kind[]): Choice[] {
  return EVERYDAY.flatMap((id) => kinds.filter((kind) => kind.running && kind.id === id)).map(({ id, label }) => ({
    id,
    label,
  }))
}

export interface Request {
  kind: string
  scope?: string
  /** What the person wants to say. */
  note: string
  /** Somebody else's text that this one answers. */
  answering: string
}

export type Revision = { previous: string; change: 'shorter' | 'again' | 'style' } | { change: 'style' }

export interface Draft {
  text: string
  model: string
}

/** The router ends by itself within 105 seconds. */
const TIMEOUT = { timeoutMs: 120_000 }

export function write(iii: Pick<ExtensionIii, 'call'>, request: Request, revision?: Revision): Promise<Draft> {
  const { kind, scope, note, answering } = request
  return iii.call<Draft>(
    'router::draft',
    {
      kind,
      text: note,
      ...(answering.trim() ? { answering } : {}),
      ...(scope ? { scope: [scope] } : {}),
      ...revision,
    },
    TIMEOUT,
  )
}
