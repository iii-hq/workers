'use client'

import { useEffect, useRef, useState } from 'react'
import type { Hue } from '@/lib/hues'
import type { Hop, SessionState } from '@/playground/loop'
import type { WorkerId } from '@/playground/types'
import { Figure } from '../figure'

export const CAST: { id: WorkerId; name: string; hue: Hue; does: string }[] = [
  { id: 'harness', name: 'harness', hue: 'orange', does: 'runs the turn' },
  { id: 'session', name: 'session-manager', hue: 'pink', does: 'keeps what was said' },
  { id: 'context', name: 'context-manager', hue: 'cyan', does: 'picks what the model reads' },
  { id: 'router', name: 'llm-router', hue: 'purple', does: 'talks to the model' },
  { id: 'docs', name: 'docs', hue: 'blue', does: 'looks a component up' },
  { id: 'app', name: 'app', hue: 'green', does: 'compiles it and runs it' },
]
export const castOf = (id: WorkerId) => CAST.find((c) => c.id === id) ?? CAST[0]

/** The shortest a call stays on the stage, ms: most take less than one. */
const DWELL_MS = 380

/** Walks through the calls at a pace one can follow, and catches up with the one that still runs. */
function useWalk(hops: Hop[]): Hop | null {
  const [at, setAt] = useState(-1)
  const last = hops.length - 1
  const since = useRef(0)
  useEffect(() => {
    if (last < 0) return setAt(-1)
    if (at >= last) return
    // Far behind (many short calls at once): it skips to the last few.
    const next = Math.max(at + 1, last - 6)
    const wait = Math.max(0, DWELL_MS - (Date.now() - since.current))
    const timer = setTimeout(() => {
      since.current = Date.now()
      setAt(next)
    }, wait)
    return () => clearTimeout(timer)
  }, [at, last])
  return hops[Math.min(at, last)] ?? null
}

/** The workers of the harness, a door each: the one that is called stands up and says by which function. */
export function Cast({ session }: { session: SessionState }) {
  const hop = useWalk(session.hops)
  const busy = session.status === 'running' || session.status === 'waiting'
  const settled = !busy && hop === (session.hops.at(-1) ?? null)
  const on = settled ? null : hop
  return (
    <ol className="cast" aria-label="The workers of the harness">
      {CAST.map((c, i) => {
        const now = on?.worker === c.id
        return (
          <li key={c.id} className={`cast-one h-${c.hue}`} data-on={now || undefined}>
            <p className="cast-name">{c.name}</p>
            <p className="cast-does">
              {now && on ? (
                <>
                  <code>{on.fn}</code>
                  <span>{session.status === 'waiting' ? 'waits to ask again' : on.note}</span>
                </>
              ) : (
                <span>{c.does}</span>
              )}
            </p>
            <Figure className="cast-fig" asleep={settled} delay={i * 0.7} />
          </li>
        )
      })}
    </ol>
  )
}
