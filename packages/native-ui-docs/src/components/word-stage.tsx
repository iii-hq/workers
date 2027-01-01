'use client'

import { ArrowRight } from '@iii-workers/icons'
import { Fragment, type ReactNode, useEffect, useState } from 'react'
import type { Hue } from '@/lib/hues'
import { Live, useNear } from './live'
import { SiteLink } from './site-link'

export interface StageWord {
  id: string
  word: string
  name: string
  hue: Hue
  line: string
  bundle: string
  icon: ReactNode
}

/** How long a word stays before the next takes the stage, until somebody picks one. */
const TURN = 7000

/** A sentence whose coloured words are screens: pointing at one puts it on the stage beside it, running. */
export function WordStage({ words, id }: { words: StageWord[]; id: string }) {
  const [at, setAt] = useState(0)
  const [held, setHeld] = useState(false)
  const [ref, near] = useNear(-120)
  useEffect(() => {
    if (held || !near || matchMedia('(prefers-reduced-motion: reduce)').matches) return
    const timer = setInterval(() => setAt((n) => (n + 1) % words.length), TURN)
    return () => clearInterval(timer)
  }, [held, near, words.length])
  const now = words[at] as StageWord
  const pick = (i: number) => {
    setHeld(true)
    setAt(i)
  }
  return (
    <div className="words" ref={ref}>
      <div className="words-side">
        <h2 className="pixel words-line" id={id}>
          A screen for{' '}
          {words.map((w, i) => (
            <Fragment key={w.id}>
              <span className="word-whole">
                {i === words.length - 1 ? 'and ' : ''}
                <button
                  type="button"
                  className={`word h-${w.hue}`}
                  aria-pressed={i === at}
                  onPointerEnter={(e) => e.pointerType === 'mouse' && pick(i)}
                  onFocus={() => pick(i)}
                  onClick={() => pick(i)}
                >
                  {w.word}
                </button>
                {i === words.length - 1 ? '.' : ','}
              </span>{' '}
            </Fragment>
          ))}
        </h2>
        <p className="words-hint">Point at a word to see it work.</p>
        <SiteLink className="btn btn-line" href="/dashboards">
          See every dashboard
          <ArrowRight size={18} aria-hidden />
        </SiteLink>
      </div>
      <div className={`stage-card h-${now.hue}`}>
        <div className="stage-head">
          {now.icon}
          <h3>{now.name}</h3>
          <SiteLink className="btn btn-on" href={`/dashboards/${now.id}`}>
            Open
          </SiteLink>
        </div>
        <p>{now.line}</p>
        <div className="stage-panel" key={now.id}>
          <Live bundle={now.bundle} width={390} />
        </div>
      </div>
    </div>
  )
}
