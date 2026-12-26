// After T3 Code's `slides.tsx`: see NOTICE.

import { useEffect, useRef } from 'react'
import type { Report } from '../../../../src/report/types'
import { CITY_DONE, type City, layCity, paintCity, RECORD_AT, towerAt } from '../city'
import * as format from '../format'
import { useLocale } from '../format'
import { useStableCallback } from '../hooks'
import type { SlideProps } from '../looks'
import { labelSize } from '../parts'
import { clamp, d, prefersReducedMotion, transportBottom, type Vp } from '../stage'
import { titleName } from '../titles'

/** Why the person earned the title, as one complete sentence. */
function reasonFor({ title, titleValue, prompts, daily, year }: Report, locale: string): string {
  const n = format.count(Math.round(titleValue), locale)
  const share = format.percent(titleValue, locale)
  switch (title) {
    case 'airTrafficController':
      return `You ran ${n} agents at once.`
    case 'middleManager':
      return `Your agents handed ${n} tasks to each other.`
    case 'absenteeBoss':
      return `Your agents worked ${n} minutes for every prompt.`
    case 'speedrunner': {
      const busiest = daily.find((day) => day.prompts === titleValue)
      return `You sent ${n} prompts ${busiest ? `on ${format.longDay(busiest.day, locale)}` : 'in one day'}.`
    }
    case 'nightShift':
      return `${share} of your prompts came after midnight.`
    case 'openingShift':
      return `${share} of your prompts came from 5 to 9 AM.`
    case 'weekendWarrior':
      return `${share} of your prompts came on weekends.`
    case 'freeAgent':
      return `Models of ${n} labs worked for you.`
    case 'regular':
      return `${format.count(prompts, locale)} prompts in ${year}.`
  }
}

export const tagSize = (vp: Vp) => (vp.portrait ? 24 : clamp(24, vp.w * 0.026, 46))

/** The person's title over their year as a city. The day that earned it goes up last. */
export function TitleSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const name = titleName(report.title)
  const reason = reasonFor(report, locale)
  const { w, h, m, portrait } = vp
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const textRef = useRef<HTMLDivElement>(null)
  const tagRef = useRef<HTMLDivElement>(null)
  const cityRef = useRef<City | null>(null)
  const pointedRef = useRef<City['record'] | null>(null)
  const startRef = useRef<number | null>(null)
  const shortDay = new Intl.DateTimeFormat(locale, {
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  })

  // The pointer paints and writes by itself. A render for every building it passes would lag.
  const show = useStableCallback((elapsed: number) => {
    const [city, tag] = [cityRef.current, tagRef.current]
    const context = canvasRef.current?.getContext('2d')
    if (city && context) paintCity(context, city, elapsed, pointedRef.current)
    if (!city || !tag) return
    const { day, prompts, height, lot } = pointedRef.current ?? city.record
    const top = pointedRef.current ? lot[3][1] - height : city.peak
    const [value, what] = tag.firstElementChild!.children
    value!.textContent = format.count(prompts, locale)
    const date = shortDay.format(Date.parse(day))
    what!.textContent = `${prompts === 1 ? 'prompt' : 'prompts'} on ${date}`
    tag.dataset.pointed = String(pointedRef.current !== null)
    const half = tag.offsetWidth / 2
    const x = clamp(m + half, (lot[0][0] + lot[2][0]) / 2, w - m * 0.5 - half)
    tag.style.transform = `translate(${x}px, ${top - 12}px) translate(-50%, -100%)`
  })

  useEffect(() => {
    const [canvas, text] = [canvasRef.current, textRef.current]
    if (!canvas || !text) return
    const city = layCity(
      report,
      vp,
      {
        right: text.offsetLeft + text.offsetWidth + 40,
        // Room for the record's own label, with air above it.
        bottom: text.offsetTop + text.offsetHeight + (tagSize(vp) + labelSize(vp)) * 1.1 + clamp(28, vp.h * 0.05, 56),
      },
      vp.h - transportBottom(vp.h) - 48 - (vp.portrait ? 22 : 30),
    )
    cityRef.current = city
    pointedRef.current = null
    if (!city) return
    canvas.width = Math.round(city.w * city.ratio)
    canvas.height = Math.round(city.h * city.ratio)
    const context = canvas.getContext('2d')
    let frame = 0
    const tick = (now: number) => {
      startRef.current = startRef.current ?? now
      const elapsed = now - startRef.current
      if (elapsed >= CITY_DONE || prefersReducedMotion()) return show(Infinity)
      if (context) paintCity(context, city, elapsed, null)
      frame = requestAnimationFrame(tick)
    }
    show(0)
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  }, [report, vp, show])

  const point = (tower: City['record'] | null) => {
    // Nothing can be read while the city still grows.
    if (performance.now() - (startRef.current ?? Infinity) < CITY_DONE) return
    if (tower === pointedRef.current) return
    pointedRef.current = tower
    show(Infinity)
  }
  const read = (event: { clientX: number; clientY: number; currentTarget: Element }) => {
    const box = event.currentTarget.getBoundingClientRect()
    const city = cityRef.current
    if (city) point(towerAt(city, event.clientX - box.left, event.clientY - box.top))
  }

  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: pointing only shows a detail of a picture that is already explained in words.
    // biome-ignore lint/a11y/useKeyWithClickEvents: pointing only shows a detail of a picture that is already explained in words.
    <div
      className="hz-abs"
      style={{ inset: 0 }}
      onPointerMove={(event) => {
        if (event.pointerType === 'mouse') read(event)
      }}
      onPointerLeave={() => point(null)}
      onClick={read}
    >
      <canvas ref={canvasRef} className="hz-abs" style={{ inset: 0, width: '100%', height: '100%' }} />
      <div
        ref={textRef}
        className="hz-abs"
        style={{
          left: m,
          top: vp.top,
          maxWidth: portrait ? w - m * 2 : w * 0.62,
          pointerEvents: 'none',
        }}
      >
        <h2
          style={{
            margin: 0,
            marginLeft: '-0.03em',
            fontSize: portrait
              ? clamp(40, Math.min(w * 0.135, h * 0.074), 96)
              : clamp(44, Math.min(w * 0.076, h * 0.135), 156),
            fontWeight: 700,
            lineHeight: 0.96,
            letterSpacing: '-0.055em',
          }}
        >
          <span className="hz-mask">
            <span className="hz-up" style={d(60)}>
              You’re the <span style={{ display: 'block', color: 'var(--hg-accent)' }}>{name}</span>
            </span>
          </span>
        </h2>
        <p className="hz-statement hz-fade" style={{ marginTop: portrait ? 12 : clamp(10, h * 0.02, 22), ...d(200) }}>
          {reason}
        </p>
      </div>
      <div ref={tagRef} className="hz-abs wr-tag" style={{ left: 0, top: 0 }}>
        <div className="hz-fade" style={d(RECORD_AT + 260)}>
          <div style={{ fontSize: tagSize(vp) }} />
          <div style={{ fontSize: labelSize(vp) }} />
        </div>
      </div>
    </div>
  )
}
