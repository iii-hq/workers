// After T3 Code's `WrappedStory.tsx`: see NOTICE.

import { Button } from '@iii-dev/console-ui'
import { ChevronLeft, ChevronRight, Pause, Play, RotateCw } from '@iii-workers/icons'
import { type KeyboardEvent, useEffect, useRef, useState } from 'react'
import type { Report } from '../../../src/report/types'
import { CardStage } from './CardStage'
import { useLocale } from './format'
import { observeResize } from './hooks'
import { ENDING, LOOKS, type SlideId, type SlideLook, slidesOf } from './looks'
import { type CardFrame, ensureWrappedFonts } from './scene'
import { buildShareCard, exportShareCard } from './shareCard'
import { shareCopyOf } from './shareCopy'
import { AgentsSlide } from './slides/Agents'
import { AwaySlide } from './slides/Away'
import { FamiliesSlide } from './slides/Families'
import { HandoffsSlide } from './slides/Handoffs'
import { HoursSlide } from './slides/Hours'
import { LongestThreadSlide } from './slides/LongestThread'
import { MainModelSlide } from './slides/MainModel'
import { PromptsPerDaySlide } from './slides/PromptsPerDay'
import { SpendSlide } from './slides/Spend'
import { FirstPromptsSlide } from './slides/Start'
import { TitleSlide } from './slides/Title'
import { WorkdaySlide } from './slides/Workday'
import { clamp, cssVars, finaleLayout, metrics, onReducedMotion, prefersReducedMotion, type Vp } from './stage'

const lookOf = (id: SlideId): SlideLook => (id === 'finale' ? ENDING : LOOKS[id])

const slideVars = (look: SlideLook, vp: Vp) =>
  cssVars({
    '--hz-m': `${look.id === 'finale' && vp.portrait ? finaleLayout(vp).edge : vp.m}px`,
    '--hg-bg': look.bg,
    '--hg-ink': look.ink,
    '--hg-dim': look.dim,
    '--hg-accent': look.accent,
    '--hg-chrome': look.dark ? '#F5F6F8' : '#111318',
  })

export function WrappedStory({
  report,
  appearance,
  titles,
  isVisible,
  onClose,
}: {
  readonly report: Report
  readonly appearance: CardFrame
  /** Titles by chat id, for the slides that show one while a pointer is on it. */
  readonly titles: Readonly<Record<string, string>>
  /** Nobody misses a slide while another tab is in front. */
  readonly isVisible: boolean
  readonly onClose: () => void
}) {
  const locale = useLocale()
  const rootRef = useRef<HTMLDivElement>(null)
  const canvasRef = useRef<HTMLDivElement>(null)
  const [vp, setVp] = useState(() => metrics(1280, 800))
  const [at, setAt] = useState(() => ({ index: 0, run: 1 }))
  const shareCopy = shareCopyOf(report, locale)
  const slides = slidesOf(report)
  const last = slides.length - 1
  const [curtain, setCurtain] = useState<{
    look: SlideLook
    dir: 'next' | 'prev'
    run: number
  } | null>(null)
  const [paused, setPaused] = useState(prefersReducedMotion)
  const [frame, setFrame] = useState<CardFrame>(appearance)
  const [, setFontsReady] = useState(false)
  const [sentence, setSentence] = useState('')
  const hadFocus = useRef(false)
  const swipe = useRef<{ x: number; y: number } | null>(null)

  const id = slides[at.index]!
  const look = lookOf(id)

  const goTo = (next: number) => {
    const index = clamp(0, next, last)
    if (index === at.index) return
    hadFocus.current = rootRef.current?.contains(document.activeElement) ?? false
    if (!prefersReducedMotion()) {
      setCurtain({ look, dir: index > at.index ? 'next' : 'prev', run: at.run })
    }
    setSentence('')
    setAt({ index, run: at.run + 1 })
  }
  const toggle = () => {
    if (at.index === last) {
      setPaused(prefersReducedMotion())
      goTo(0)
    } else setPaused((value) => !value)
  }
  const step = (delta: number) => goTo(at.index + delta)

  useEffect(() => {
    const element = canvasRef.current
    if (!element) return
    const read = () => setVp(metrics(element.clientWidth, element.clientHeight))
    read()
    return observeResize(element, read)
  }, [])

  useEffect(() => {
    let alive = true
    void ensureWrappedFonts().then(() => alive && setFontsReady(true))
    return () => {
      alive = false
    }
  }, [])

  useEffect(() => onReducedMotion(() => setPaused(true)), [])
  useEffect(() => rootRef.current?.focus({ preventScroll: true }), [])
  // The button that had the focus can be gone on the next slide, and the keys with it.
  useEffect(() => {
    if (at.run > 1 && hadFocus.current && document.activeElement === document.body)
      rootRef.current?.focus({ preventScroll: true })
  }, [at.run])
  // Numbers count up inside the sentence, the longest for 3.1 seconds, so a screen reader hears it
  // once they stand still. In a hidden pane there is no sentence to read.
  useEffect(() => {
    if (!isVisible) return
    const timer = window.setTimeout(() => setSentence(canvasRef.current?.querySelector('h2')?.innerText ?? ''), 3_500)
    return () => window.clearTimeout(timer)
  }, [at.run, isVisible])
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return
    if (event.key === 'Escape') onClose()
    else if (event.key === 'ArrowRight') step(1)
    else if (event.key === 'ArrowLeft') step(-1)
    else if (event.key === ' ') {
      // A control reached with Tab keeps its own Space.
      if ((event.target as Element).closest('button')) return
      toggle()
    } else return
    event.preventDefault()
    event.stopPropagation()
  }

  const threadTitle = (threadId: string) => titles[threadId]
  const props = { report, vp, look, threadTitle }

  const slide = () => {
    switch (id) {
      case 'start':
        return <FirstPromptsSlide {...props} />
      case 'families':
        return <FamiliesSlide {...props} />
      case 'mainModel':
        return <MainModelSlide {...props} />
      case 'spend':
        return <SpendSlide {...props} />
      case 'handoffs':
        return <HandoffsSlide {...props} />
      case 'hours':
        return <HoursSlide {...props} />
      case 'promptsPerDay':
        return <PromptsPerDaySlide {...props} />
      case 'agents':
        return <AgentsSlide {...props} />
      case 'away':
        return <AwaySlide {...props} />
      case 'longestThread':
        return <LongestThreadSlide {...props} />
      case 'workday':
        return <WorkdaySlide {...props} />
      case 'title':
        return <TitleSlide {...props} />
      case 'finale': {
        const layout = vp.portrait ? 'port' : 'land'
        return (
          <CardStage
            year={report.year}
            vp={vp}
            scene={buildShareCard(report, layout, frame, shareCopy)}
            caption="See you next year."
            frame={frame}
            setFrame={setFrame}
            exportPng={() => exportShareCard(report, layout, frame, shareCopy)}
            onBack={() => step(-1)}
            onReplay={toggle}
            onClose={onClose}
          />
        )
      }
    }
  }

  const hideTransport = id === 'finale' && !finaleLayout(vp).bar

  return (
    <section
      aria-label="Your year"
      className="hz-root hg-root"
      lang={locale}
      ref={rootRef}
      tabIndex={-1}
      onKeyDown={onKey}
      onClick={(event) => {
        // A pointer click must not leave a control focused, or the next Space presses it again.
        if (event.detail > 0) rootRef.current?.focus({ preventScroll: true })
      }}
    >
      <p role="status" className="wr-said">
        {sentence}
      </p>
      <div
        ref={canvasRef}
        className="hz-canvas"
        data-slide={id}
        data-tone={look.dark ? 'dark' : 'light'}
        style={slideVars(look, vp)}
        onPointerDown={(event) => {
          swipe.current = (event.target as Element).closest('button') ? null : { x: event.clientX, y: event.clientY }
        }}
        onPointerUp={(event) => {
          const start = swipe.current
          swipe.current = null
          if (!start) return
          const dx = event.clientX - start.x
          if (Math.abs(dx) > 44 && Math.abs(dx) > Math.abs(event.clientY - start.y) * 1.3) {
            step(dx < 0 ? 1 : -1)
          }
        }}
        onPointerCancel={() => {
          swipe.current = null
        }}
      >
        <div key={at.run} className="hz-beat">
          {slide()}
        </div>

        <div className="hg-chrome">
          {hideTransport ? null : (
            <div className="hz-transport">
              <Button variant="secondary" className="hz-button" onClick={() => (at.index === 0 ? onClose() : step(-1))}>
                <ChevronLeft />
                <>Back</>
              </Button>
              {at.index === last ? null : (
                <Button variant="secondary" className="hz-button" aria-pressed={paused} onClick={toggle}>
                  <span className="hz-pill">
                    <span
                      key={at.run}
                      className={`hz-pill-prog run${paused || !isVisible ? ' hold' : ''}`}
                      style={{ background: look.accent, ...cssVars({ '--dur': `${look.dur}ms` }) }}
                      onAnimationEnd={() => step(1)}
                    />
                  </span>
                  {paused ? <Play /> : <Pause />}
                  {paused ? 'Play' : 'Pause'}
                </Button>
              )}
              {at.index === last ? (
                <Button variant="secondary" className="hz-button" onClick={toggle}>
                  <>Replay</>
                  <RotateCw />
                </Button>
              ) : (
                <Button variant="secondary" className="hz-button" onClick={() => step(1)}>
                  <>Next</>
                  <ChevronRight />
                </Button>
              )}
            </div>
          )}
        </div>

        {curtain ? (
          <div
            key={curtain.run}
            className={`hg-curtain ${curtain.dir}`}
            style={slideVars(curtain.look, vp)}
            onAnimationEnd={(event) => {
              if (event.target === event.currentTarget) setCurtain(null)
            }}
          >
            <div className="hg-curtain-inner" />
          </div>
        ) : null}
      </div>
    </section>
  )
}
