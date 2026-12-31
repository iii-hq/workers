'use client'

import { highlightLines } from '@iii-dev/native-ui-web/highlight'
import { ArrowLeft, ArrowRight, Pause, Play } from '@iii-workers/icons'
import { type CSSProperties, Fragment, useEffect, useState } from 'react'
import { RELAY } from '@/lib/relay'
import { Figure } from './figure'
import { useNear } from './live'

const STEP_MS = 4600

/**
 * Eight workers and one night: what happens goes from one to the next, and the field takes the colour of whoever
 * has it. Under it, the lines that join each to the one before.
 */
export function Relay() {
  const [at, setAt] = useState(0)
  const [going, setGoing] = useState(false)
  const [ref, near] = useNear(-260)
  const [touched, setTouched] = useState(false)
  // It starts by itself when it is looked at, unless motion is unwelcome or somebody took over.
  useEffect(() => {
    if (!near) return setGoing(false)
    if (!touched && !matchMedia('(prefers-reduced-motion: reduce)').matches) setGoing(true)
  }, [near, touched])
  useEffect(() => {
    if (!going) return
    const timer = setTimeout(() => {
      if (at === RELAY.length - 1) setGoing(false)
      else setAt(at + 1)
    }, STEP_MS)
    return () => clearTimeout(timer)
  }, [going, at])
  const go = (to: number) => {
    setTouched(true)
    setGoing(false)
    setAt((to + RELAY.length) % RELAY.length)
  }
  const step = RELAY[at]
  const over = !going && at === RELAY.length - 1
  return (
    <div className={`relay h-${step.hue}`} ref={ref}>
      <div className="relay-stage" style={{ '--at': at, '--n': RELAY.length } as CSSProperties}>
        <p className="pixel relay-says" key={at} aria-live="polite">
          {step.says}
        </p>
        <span className="relay-baton" key={`baton-${at}`} data-first={at === 0 || undefined}>
          <code>{step.fn}</code>
        </span>
        <ol className="relay-row">
          {RELAY.map((s, i) => (
            <li key={s.worker} data-now={i === at || undefined}>
              <button
                type="button"
                onClick={() => go(i)}
                aria-label={`${s.worker}: ${s.says}`}
                aria-current={i === at || undefined}
              >
                <Figure className="relay-fig" asleep={i > at} delay={i * 0.5} />
                <span>{s.worker}</span>
              </button>
            </li>
          ))}
        </ol>
      </div>
      <div className="relay-under">
        <div className="relay-code">
          {step.code ? (
            <pre className="nui-root" data-theme="dark" key={at}>
              <code>
                {highlightLines(step.code, 'ts').map((line, i) => (
                  <Fragment key={i}>
                    {i > 0 ? '\n' : null}
                    {line.segments.map((s, j) => (
                      <span key={j} className={s.kind ? `nui-c-${s.kind}` : undefined}>
                        {s.text}
                      </span>
                    ))}
                  </Fragment>
                ))}
              </code>
            </pre>
          ) : (
            <p key={at}>{step.itself}</p>
          )}
        </div>
        <div className="relay-acts">
          <button type="button" className="btn btn-on" aria-label="The step before" onClick={() => go(at - 1)}>
            <ArrowLeft size={18} aria-hidden />
          </button>
          <button
            type="button"
            className="btn btn-on relay-play"
            onClick={() => {
              setTouched(true)
              if (at === RELAY.length - 1) setAt(0)
              setGoing(!going)
            }}
          >
            {going ? <Pause size={18} aria-hidden /> : <Play size={18} aria-hidden />}
            {going ? 'Pause' : over ? 'Again' : 'Play'}
          </button>
          <button type="button" className="btn btn-on" aria-label="The next step" onClick={() => go(at + 1)}>
            <ArrowRight size={18} aria-hidden />
          </button>
        </div>
      </div>
    </div>
  )
}
