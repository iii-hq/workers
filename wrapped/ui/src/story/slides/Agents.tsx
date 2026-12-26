// After T3 Code's `slides.tsx`: see NOTICE.
import { useState } from 'react'
import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { HOUR_MS, Key, Label, Passed, Slide } from '../parts'
import { clamp, d } from '../stage'
import { RISE } from './Away'
import { SWEEP_DELAY } from './MainModel'

/** The minutes up to the peak play out: agents start one by one until all of them run. */
export function AgentsSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const { at, spans } = report.peak!
  const [pointed, setPointed] = useState<number | null>(null)
  // The window holds most runs whole; a long one runs off its edge.
  const reach = (read: (span: (typeof spans)[number]) => number) => {
    const sorted = spans.map(read).sort((a, b) => a - b)
    return clamp(HOUR_MS / 12, sorted[Math.floor(sorted.length * 0.85)]! * 1.08, 3 * HOUR_MS)
  }
  const before = reach((span) => at - span.startedAt)
  const after = reach((span) => span.endedAt - at)
  const now = vp.portrait ? 60 : 64
  const startOf = (time: number) => clamp(0, 1 - (at - time) / before, 1)
  const most = Math.max(4, Math.floor((vp.h * 0.5) / (vp.portrait ? 12 : 13)))
  const lanes = spans.slice(0, most)
  const clock = (time: number) => new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: '2-digit' }).format(time)
  const run = pointed === null ? undefined : lanes[pointed]
  return (
    <Slide
      vp={vp}
      title={
        <>
          You had{' '}
          <Key>
            <Passed marks={spans.map((span) => startOf(span.startedAt))} delay={SWEEP_DELAY} duration={RISE} zeros />{' '}
            agents
          </Key>{' '}
          running at once.
        </>
      }
    >
      <div
        style={{
          position: 'relative',
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
          justifyContent: 'center',
          paddingTop: vp.portrait ? 30 : 38,
        }}
        onPointerLeave={() => setPointed(null)}
      >
        {lanes.map((span, index) => {
          const start = startOf(span.startedAt)
          const left = start * now
          const right = now + clamp(0, (span.endedAt - at) / after, 1) * (100 - now)
          const thin = {
            position: 'absolute',
            top: '18%',
            bottom: '18%',
          } as const
          return (
            // biome-ignore lint/a11y/useKeyWithClickEvents: pointing only shows a detail of a picture that is already explained in words.
            <div
              role="img"
              aria-label={`${clock(span.startedAt)} to ${clock(span.endedAt)}`}
              key={`${span.startedAt}-${span.endedAt}-${String(index)}`}
              style={{
                position: 'relative',
                flex: 1,
                minHeight: 0,
                maxHeight: vp.portrait ? 104 : 96,
                opacity: pointed === null || pointed === index ? 1 : 0.28,
                transition: 'opacity 160ms ease',
              }}
              onPointerEnter={(event) => {
                if (event.pointerType === 'mouse') setPointed(index)
              }}
              onClick={() => setPointed(index)}
            >
              <span
                className="wr-run"
                style={{
                  ...thin,
                  left: `${left}%`,
                  width: `max(6px, ${now - left}%)`,
                  borderRadius: '999px 0 0 999px',
                  background: 'linear-gradient(90deg, #7DE3FF, #FFFFFF 85%)',
                  animationDuration: `${Math.max(120, Math.round((1 - start) * RISE))}ms`,
                  ...d(SWEEP_DELAY + Math.round(start * RISE)),
                }}
              />
              <span
                className="wr-run"
                style={{
                  ...thin,
                  left: `${now}%`,
                  width: `max(4px, ${right - now}%)`,
                  borderRadius: '0 999px 999px 0',
                  background: 'rgba(255,255,255,.3)',
                  animationDuration: '700ms',
                  ...d(SWEEP_DELAY + RISE + 260),
                }}
              />
            </div>
          )
        })}
        <div
          aria-hidden="true"
          className="wr-sweep"
          style={{
            position: 'absolute',
            top: vp.portrait ? 26 : 32,
            bottom: 0,
            left: 0,
            width: `${now}%`,
            borderRight: '3px solid #FFFFFF',
            pointerEvents: 'none',
            animationDuration: `${RISE}ms`,
            ...d(SWEEP_DELAY),
          }}
        />
        <span
          className="hz-fade"
          style={{
            position: 'absolute',
            top: 0,
            left: 0,
            width: `${now}%`,
            display: 'flex',
            justifyContent: 'flex-end',
            pointerEvents: 'none',
            ...d(SWEEP_DELAY + RISE),
          }}
        >
          <Label
            vp={vp}
            strong
            style={{
              fontSize: vp.portrait ? 18 : clamp(20, vp.w * 0.019, 32),
              fontWeight: 700,
              lineHeight: 1,
              letterSpacing: '-0.04em',
            }}
          >
            {clock(at)}
          </Label>
        </span>
      </div>
      <div style={{ display: 'flex', justifyContent: 'space-between', marginTop: 14, gap: 16 }}>
        <Label vp={vp} strong>
          {run ? (
            <>
              {clock(run.startedAt)} to {clock(run.endedAt)},{' '}
              {format.count(Math.max(1, Math.round((run.endedAt - run.startedAt) / 60_000)), locale)} min
            </>
          ) : (
            new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric' }).format(at)
          )}
        </Label>
      </div>
    </Slide>
  )
}
