'use client'

import { ArrowRight } from '@iii-workers/icons'
import { type CSSProperties, useCallback, useEffect, useRef, useState } from 'react'
import { WORKERS } from '@/lib/workers'
import { Figure } from './figure'
import { Fit, useNear } from './live'
import { type Act, type Wire, WorkerApp } from './worker-app'

/** How many lines of what goes by are kept. */
const LINES = 40

/** What a call carried, in one short line. */
export function brief(value: unknown): string {
  if (value === null || value === undefined) return ''
  const text = JSON.stringify(value)
  if (!text || text === '{}') return ''
  return text.length > 90 ? `${text.slice(0, 88)}…` : text
}

interface Line extends Wire {
  id: number
}

/**
 * The workers, standing in a row. The one that is open is awake, and holds its own app: the one it ships, over a
 * world of made-up data. Beside it, each call the app makes and each event it hears, as they go by.
 */
export function WorkerRow({ first = 0 }: { first?: number }) {
  const [at, setAt] = useState(first)
  const [ref, near] = useNear(300, true)
  const [acts, setActs] = useState<Act[]>([])
  const [lines, setLines] = useState<Line[]>([])
  const [hop, setHop] = useState(0)
  const next = useRef(1)
  const now = WORKERS[at] as (typeof WORKERS)[number]

  // biome-ignore lint/correctness/useExhaustiveDependencies: another worker starts with nothing said
  useEffect(() => {
    setLines([])
    setActs([])
  }, [at])
  const hear = useCallback((wire: Wire) => {
    setLines((all) => [{ ...wire, id: next.current++ }, ...all].slice(0, LINES))
    setHop((n) => n + 1)
  }, [])

  return (
    <div className="row-of" ref={ref}>
      {WORKERS.map((w, i) => {
        const open = i === at
        const Icon = w.icon
        return (
          <div
            key={w.id}
            className={`one h-${w.hue}`}
            data-open={open || undefined}
            style={{ '--stands': w.stands, '--i': i + 1 } as CSSProperties}
          >
            <span className="one-head" key={open ? `hop-${hop}` : 'still'} data-hop={(open && hop > 0) || undefined}>
              <Figure u="var(--one)" stem={0} asleep={!open} delay={i * 0.4} />
            </span>
            {open ? (
              <div className="one-body">
                <div className="one-side">
                  <div className="one-title">
                    <Icon size={26} aria-hidden />
                    <h3>{w.name}</h3>
                  </div>
                  <p>
                    <b>{w.verb}.</b> {w.about}
                  </p>
                  <div className="one-acts">
                    {acts.map((a) => (
                      <button key={a.label} type="button" className="btn btn-on" onClick={() => void a.run()}>
                        {a.label}
                      </button>
                    ))}
                  </div>
                  <div className="wire">
                    <p className="wire-title">What goes by</p>
                    <ol>
                      {lines.map((l) => (
                        <li key={l.id} data-kind={l.error ? 'error' : l.kind}>
                          <span className="wire-way" aria-hidden>
                            {l.kind === 'call' ? '→' : '←'}
                          </span>
                          <code>{l.fn}</code>
                          <span className="wire-what">{l.error ?? brief(l.payload)}</span>
                        </li>
                      ))}
                    </ol>
                  </div>
                </div>
                <div className="one-panel ph-no-capture">
                  {near ? (
                    <Fit width={390}>
                      <WorkerApp key={w.id} id={w.id} onWire={hear} onReady={setActs} />
                    </Fit>
                  ) : null}
                </div>
              </div>
            ) : (
              <button type="button" className="one-shut" onClick={() => setAt(i)} aria-label={`${w.name}: ${w.verb}`}>
                <Icon size={24} aria-hidden />
                <span>{w.name}</span>
                <i aria-hidden>
                  <ArrowRight size={18} />
                </i>
              </button>
            )}
          </div>
        )
      })}
      <p className="sr-only" aria-live="polite">
        {now.name}
      </p>
    </div>
  )
}
