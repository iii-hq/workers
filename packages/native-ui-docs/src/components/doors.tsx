'use client'

import { ArrowRight, ChartLine, LayoutGrid, Sparkles, Zap } from '@iii-workers/icons'
import { useState } from 'react'
import { Figure, LivingMark } from './figure'
import { SiteLink } from './site-link'

/**
 * The way in: a column of colour for each place to go, each with somebody in it who sleeps until it is looked at.
 */
export function Doors({
  components,
  dashboards,
  workers,
}: {
  components: number
  dashboards: number
  workers: number
}) {
  const [awake, setAwake] = useState<string | null>(null)
  const wake = (id: string) => ({
    onPointerEnter: () => setAwake(id),
    onPointerLeave: () => setAwake(null),
    onFocus: () => setAwake(id),
    onBlur: () => setAwake(null),
  })
  return (
    <section className="doors" id="hello" aria-label="Welcome">
      <div className="door door-main h-orange">
        <h1 className="pixel door-title">
          Screens
          <br />
          for <LivingMark />
          <span className="sr-only">iii</span>
        </h1>
        <p className="door-lead">
          A worker ships one small script. The app draws it with native parts on the phone, on the computer, and right
          here.
        </p>
        <div className="door-start">
          <SiteLink className="btn btn-on" href="/start">
            Start here
            <ArrowRight size={18} aria-hidden />
          </SiteLink>
        </div>
        <Figure className="door-big" tie />
      </div>
      <SiteLink href="/catalog" className="door h-purple" {...wake('components')}>
        <LayoutGrid size={26} aria-hidden />
        <h2>Components</h2>
        <p>{components} parts, every one of them alive on its page.</p>
        <Figure className="door-one" asleep={awake !== 'components'} />
      </SiteLink>
      <SiteLink href="/dashboards" className="door h-blue" {...wake('dashboards')}>
        <ChartLine size={26} aria-hidden />
        <h2>Dashboards</h2>
        <p>{dashboards} whole screens, from a coffee shop to a launch pad.</p>
        <span className="door-steps" aria-hidden>
          {[0.24, 0.42, 0.34, 0.62, 0.86].map((h, i) => (
            <Figure key={h} stem={`${h * 100}%`} asleep={awake !== 'dashboards'} delay={i * 0.5} />
          ))}
        </span>
      </SiteLink>
      <SiteLink href="/workers" className="door h-pink" {...wake('workers')}>
        <Zap size={26} aria-hidden />
        <h2>Workers</h2>
        <p>{workers} real apps, running over a made-up company.</p>
        <span className="door-crowd" aria-hidden>
          {[0.5, 0.86, 0.36, 0.7].map((h, i) => (
            <Figure key={h} stem={`${h * 100}%`} asleep={awake !== 'workers' && i !== 1} delay={i * 0.9} />
          ))}
        </span>
      </SiteLink>
      <SiteLink href="/playground" className="door h-green" {...wake('playground')}>
        <Sparkles size={26} aria-hidden />
        <h2>Playground</h2>
        <p>Say what you want to see. An agent builds it here, on your own key.</p>
        <Figure className="door-one" asleep={awake !== 'playground'} delay={0.4} />
      </SiteLink>
    </section>
  )
}
