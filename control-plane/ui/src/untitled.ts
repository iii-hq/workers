/** An agent session has no title for its first seconds: until it does, it is called by the start of what the person asked. */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { DetailSnapshot } from './api'
import { firstInstruction } from './api-company'
import { rowKindWord } from './model-work'
import type { GetResponse } from './types'

export type Names = ReadonlyMap<string, string>

interface Work {
  id: string
  kind: string
  name: string
  /** The session, when the list says it. */
  session?: string
}

const LONGEST = 60

/** The first line with words, cut between two of them. */
export function startOf(text: string): string {
  const line = text.split('\n').map((l) => l.trim().replace(/\s+/g, ' ')).find(Boolean) ?? ''
  if (line.length <= LONGEST) return line
  const cut = line.slice(0, LONGEST)
  return `${cut.slice(0, cut.lastIndexOf(' ') > LONGEST / 2 ? cut.lastIndexOf(' ') : LONGEST).replace(/[\s,.;:]+$/, '')}…`
}

/** The harness publishes the kind's own word as the name of a session with no title. */
export const untitled = (a: Pick<Work, 'kind' | 'name'>): boolean => a.kind === 'agent.session' && (!a.name || a.name === rowKindWord('agent'))

/** The row under that name, until it has its own. */
export function withName<T extends { kind: string; name: string }>(row: T, id: string, names: Names): T {
  const name = untitled(row) ? names.get(id) : undefined
  return name ? { ...row, name } : row
}

/** What a detail shows, called what its row is called. */
export function useNamedDetail(iii: ExtensionIii, detail: DetailSnapshot | null): DetailSnapshot | null {
  const works = useMemo(() => (detail ? [{ ...detail.get.activity, session: detail.get.activity.external_id ?? undefined }] : []), [detail])
  const names = useAskedNames(iii, works)
  return useMemo(() => {
    if (!detail) return null
    const { get, explain } = detail
    return { ...detail, get: { ...get, activity: withName(get.activity, get.activity.id, names) }, explain: { ...explain, activity: withName(explain.activity, get.activity.id, names) } }
  }, [detail, names])
}

/** What was asked of each session with no title. Read once each, and again with the next list when it was not there yet. */
export function useAskedNames(iii: ExtensionIii, works: readonly Work[]): Names {
  const [names, setNames] = useState<Names>(new Map())
  const reading = useRef(new Set<string>())
  useEffect(() => {
    for (const work of works) {
      if (!untitled(work) || names.has(work.id) || reading.current.has(work.id)) continue
      reading.current.add(work.id)
      const session = work.session ? Promise.resolve(work.session) : iii.call<GetResponse>('control-plane::activities::get', { activity_id: work.id }).then((r) => r.activity.external_id)
      session
        .then((id) => (id ? firstInstruction(iii, id) : ''))
        .then((text) => startOf(text) && setNames((known) => new Map(known).set(work.id, startOf(text))))
        .catch(() => undefined)
        .finally(() => reading.current.delete(work.id))
    }
  }, [iii, works, names])
  return names
}
