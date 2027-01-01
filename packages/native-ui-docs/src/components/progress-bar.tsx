'use client'

import { ArrowDown, ArrowUp } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import type { Hue } from '@/lib/hues'
import { Figure } from './figure'

export interface Stop {
  id: string
  title: string
  hue: Hue
}

/**
 * The bar at the foot of a sectioned page: a figure for each section (the ones behind stand filled, the ones ahead
 * are outlines), where one is, and the way to the next.
 */
export function ProgressBar({ stops, end }: { stops: Stop[]; end: { title: string; href: string } }) {
  const [at, setAt] = useState(0)
  useEffect(() => {
    let frame = 0
    const read = () => {
      frame = 0
      const line = window.innerHeight * 0.45
      let now = 0
      stops.forEach((s, i) => {
        const top = document.getElementById(s.id)?.getBoundingClientRect().top
        if (top !== undefined && top <= line) now = i
      })
      if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 4) now = stops.length - 1
      setAt(now)
    }
    const ask = () => {
      frame ||= requestAnimationFrame(read)
    }
    read()
    window.addEventListener('scroll', ask, { passive: true })
    window.addEventListener('resize', ask)
    return () => {
      cancelAnimationFrame(frame)
      window.removeEventListener('scroll', ask)
      window.removeEventListener('resize', ask)
    }
  }, [stops])

  const go = (i: number) => {
    const calm = matchMedia('(prefers-reduced-motion: reduce)').matches
    document.getElementById(stops[i]?.id ?? '')?.scrollIntoView({ behavior: calm ? 'auto' : 'smooth', block: 'start' })
  }
  const next = stops[at + 1]
  return (
    <nav className="foot-bar" aria-label="Sections of this page">
      <div className="foot-bar-inner">
        <p className="foot-name">
          <b>{stops[at]?.title}</b>
          <span>
            {at + 1} of {stops.length}
          </span>
        </p>
        <ol className="foot-figures">
          {stops.map((s, i) => (
            <li key={s.id}>
              <button
                type="button"
                className={`foot-figure h-${s.hue}`}
                data-state={i === at ? 'now' : i < at ? 'past' : 'ahead'}
                aria-current={i === at ? 'step' : undefined}
                aria-label={s.title}
                title={s.title}
                onClick={() => go(i)}
              >
                <Figure u={13} stem={32} hollow={i > at} />
              </button>
            </li>
          ))}
        </ol>
        <div className="foot-go">
          <button
            type="button"
            className="btn btn-ghost"
            aria-label="Back"
            disabled={at === 0}
            onClick={() => go(at - 1)}
          >
            <ArrowUp size={18} aria-hidden />
          </button>
          {next ? (
            <button type="button" className="btn btn-main" onClick={() => go(at + 1)}>
              {next.title}
              <ArrowDown size={18} aria-hidden />
            </button>
          ) : (
            <a className="btn btn-main" href={end.href}>
              {end.title}
            </a>
          )}
        </div>
      </div>
    </nav>
  )
}
