// After T3 Code's `slides.tsx`: see NOTICE.
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import * as format from '../format'
import { useLocale } from '../format'
import { lapsOf, layLaps, middleOf, paintLaps, partAt } from '../laps'
import type { SlideProps } from '../looks'
import { Count, headlineSize, Label, labelSize, Plural } from '../parts'
import { clamp, d, prefersReducedMotion, transportBottom } from '../stage'
import { tagSize } from './Title'

export const LAPS_START = 420

export const LAPS_TIME = 2700

/** Starts and stops gently, so the first lap can be seen. */
export const easeInOut = (t: number) => (t < 0.5 ? 2 * t * t : 1 - (2 - 2 * t) ** 2 / 2)

/** A clock that keeps going round: one lap is all the hours a day has. */
export function WorkdaySlide({ report, vp, threadTitle }: SlideProps) {
  const locale = useLocale()
  const { w, h, m, portrait } = vp
  const workday = report.workday!
  const { agentHours, threads } = workday
  const laps = lapsOf(layLaps(workday))
  const bottom = Math.round(transportBottom(h) + 48 + (portrait ? 26 : 30))
  const top = portrait ? vp.top + headlineSize(vp) * 4 + 28 : vp.top
  const radius = Math.max(
    40,
    Math.floor(
      portrait ? Math.min((w - m * 2) / 2, (h - top - bottom - 34) / 2) : Math.min(w * 0.245, (h - top - bottom) / 2),
    ),
  )
  const textRef = useRef<HTMLDivElement>(null)
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const startRef = useRef<number | null>(null)
  const [pointed, setPointed] = useState<ReturnType<typeof partAt>>(null)
  const thread = pointed?.thread ?? null

  useEffect(() => {
    const context = canvasRef.current?.getContext('2d')
    if (!context) return
    const ratio = Math.min(window.devicePixelRatio || 1, 2)
    context.canvas.width = Math.round(radius * 2 * ratio)
    context.canvas.height = Math.round(radius * 2 * ratio)
    const parts = layLaps(workday)
    let frame = 0
    const tick = (now: number) => {
      startRef.current = startRef.current ?? now
      const t = prefersReducedMotion() ? 1 : clamp(0, (now - startRef.current - LAPS_START) / LAPS_TIME, 1)
      paintLaps(context, parts, radius, ratio, easeInOut(t) * laps, thread)
      if (t < 1) frame = requestAnimationFrame(tick)
    }
    tick(performance.now())
    return () => cancelAnimationFrame(frame)
  }, [workday, laps, radius, thread])

  useLayoutEffect(() => {
    const text = textRef.current!
    const title = text.querySelector('h2')!
    const words = title.firstElementChild!
    // The number still counts up, but its room is that of the last one.
    const number = title.querySelector('[data-hours]')!.firstElementChild!
    const counted = number.textContent
    number.textContent = format.count(Math.round(agentHours), locale)
    const least = headlineSize(vp)
    const linesAt = (size: number) => {
      title.style.fontSize = `${size}px`
      return Math.round(title.offsetHeight / size)
    }
    const lines = linesAt(least)
    let next = portrait ? least : Math.floor(least * 1.5)
    const fits = () =>
      linesAt(next) <= lines && words.scrollWidth <= words.clientWidth && text.offsetHeight <= h - top - bottom - 48
    while (next > least && !fits()) next = Math.max(least, next - 2)
    title.style.fontSize = `${next}px`
    number.textContent = counted
  }, [vp, portrait, h, top, bottom, agentHours, locale])

  const read = (event: { clientX: number; clientY: number; currentTarget: Element }) => {
    // Nothing can be read while the clock still runs.
    if (performance.now() - (startRef.current ?? Infinity) < LAPS_START + LAPS_TIME) return
    const box = event.currentTarget.getBoundingClientRect()
    setPointed(partAt(layLaps(workday), radius, event.clientX - box.left, event.clientY - box.top))
  }
  const center = pointed ? middleOf(pointed, laps, radius) : null
  const left = portrait ? (w - radius * 2) / 2 : w - m - radius * 2
  const title = pointed ? threadTitle(threads[pointed.thread]!.threadId) : undefined
  const hours = pointed ? threads[pointed.thread]!.hours : 0
  return (
    <>
      <div
        ref={textRef}
        className="hz-abs"
        style={{ left: m, top: vp.top, width: portrait ? w - m * 2 : left - m - 40 }}
      >
        <h2
          style={{
            margin: 0,
            marginLeft: '-0.03em',
            fontSize: headlineSize(vp),
            fontWeight: 700,
            lineHeight: 1,
            letterSpacing: '-0.05em',
            textWrap: 'balance',
          }}
        >
          <span className="hz-mask">
            <span className="hz-up" style={d(60)}>
              Your agents worked{' '}
              <span style={{ display: 'block', color: 'var(--hg-accent)' }}>
                <span data-hours>
                  <Count
                    to={agentHours}
                    ms={LAPS_START}
                    dur={LAPS_TIME}
                    ease={easeInOut}
                    fmt={(value) => format.count(Math.max(1, Math.round(value)), locale)}
                  />
                </span>{' '}
                hours
              </span>
              in one day.
            </span>
          </span>
        </h2>
      </div>
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: pointing only shows a detail of a picture that is already explained in words. */}
      <div
        role="img"
        aria-label="A ring for every full day the agents worked"
        className="hz-abs"
        style={{
          left,
          top: portrait ? top : top + (h - top - bottom - radius * 2) / 2,
          width: radius * 2,
          height: radius * 2,
        }}
        onPointerMove={(event) => {
          if (event.pointerType === 'mouse') read(event)
        }}
        onPointerLeave={() => setPointed(null)}
        onClick={read}
      >
        <canvas ref={canvasRef} style={{ width: '100%', height: '100%' }} />
        <div
          className="hz-abs"
          style={{
            inset: 0,
            display: 'flex',
            flexDirection: 'column',
            alignItems: 'center',
            justifyContent: 'center',
            pointerEvents: 'none',
          }}
        >
          <span
            style={{
              fontSize: radius * 0.25,
              fontWeight: 700,
              lineHeight: 1,
              letterSpacing: '-0.05em',
              fontVariantNumeric: 'tabular-nums',
            }}
          >
            <Count
              to={laps}
              ms={LAPS_START}
              dur={LAPS_TIME}
              ease={easeInOut}
              fmt={(value) =>
                value.toLocaleString(locale, {
                  minimumFractionDigits: 1,
                  maximumFractionDigits: 1,
                })
              }
            />
          </span>
          <Label vp={vp} strong style={{ fontSize: Math.max(12, radius * 0.07) }}>
            <>days</>
          </Label>
        </div>
        {center && pointed ? (
          <div
            className="hz-abs wr-tag"
            data-pointed="true"
            style={{
              left: 0,
              top: 0,
              maxWidth: 360,
              // Close to the edge of the screen, the label moves in as far as it is wide.
              transform: `translate(${center.x}px, ${center.y - 10}px) translate(-${clamp(50, (100 * (center.x + 200 - (w - left))) / 360 + 50, 100)}%, -100%)`,
            }}
          >
            <div>
              <div style={{ fontSize: tagSize(vp) * 0.72 }}>
                {hours < 1
                  ? format.unit(Math.max(1, Math.round(hours * 60)), 'minute', locale)
                  : format.unit(Number(hours.toFixed(1)), 'hour', locale)}
              </div>
              {title === undefined ? null : (
                <div style={{ fontSize: labelSize(vp), overflow: 'hidden', textOverflow: 'ellipsis' }}>{title}</div>
              )}
            </div>
          </div>
        ) : null}
      </div>
      <div className="hz-abs" style={{ left: m, right: m, bottom }}>
        <Label vp={vp}>
          {format.longDay(workday.day, locale)},{' '}
          <Plural n={threads.length} one={<>{format.count(threads.length, locale)} chat</>}>
            {format.count(threads.length, locale)} chats
          </Plural>
        </Label>
      </div>
    </>
  )
}
