// After T3 Code's `slides.tsx`: see NOTICE.
import { useState } from 'react'
import type { Report } from '../../../../src/report/types'
import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { HOUR_MS, Key, Label, Plural, Slide } from '../parts'
import { clamp, d } from '../stage'
import { SWEEP_DELAY } from './MainModel'

export const RISE = 2200

export const AWAY_TIME = 2600

export type Run = NonNullable<Report['away']>['spans'][number]

/** Every run in a lane that is free when it starts: its thread's last one, or else the first. */
export function lanesOf(spans: readonly Run[]): ReadonlyArray<readonly Run[]> {
  const lanes: Run[][] = []
  for (const span of spans) {
    const free = lanes.filter((lane) => lane.at(-1)!.endedAt <= span.startedAt)
    const lane = free.find((entry) => entry.at(-1)!.threadId === span.threadId) ?? free[0]
    if (lane) lane.push(span)
    else lanes.push([span])
  }
  return lanes
}

export const THREAD_COLORS = ['#06281D', '#0B6B4B', '#12A572', '#57D3A0'] as const

/** The break in which agents worked the most. A pointer reads any moment of it. */
export function AwaySlide({ report, vp, threadTitle }: SlideProps) {
  const locale = useLocale()
  const [pointed, setPointed] = useState<number | null>(null)
  const [thread, setThread] = useState<string | undefined>()
  const { startedAt, endedAt, agentHours, spans } = report.away!
  const threads = Array.from(new Set(spans.map(({ threadId }) => threadId)))
  const lanes = lanesOf(spans)
  const length = endedAt - startedAt
  const place = (time: number) => ((time - startedAt) / length) * 100
  const clock = (time: number) => new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: '2-digit' }).format(time)
  const runs = (span: Run, time: number) => span.startedAt <= time && span.endedAt > time
  const read = (event: { clientX: number; target: EventTarget; currentTarget: Element }) => {
    const box = event.currentTarget.getBoundingClientRect()
    const share = clamp(0, (event.clientX - box.left) / box.width, 0.9999)
    setThread(event.target instanceof HTMLElement ? event.target.dataset.thread : undefined)
    // Steps of a two-hundredth keep a moving pointer from drawing the same picture again.
    setPointed(startedAt + (Math.floor(share * 200) / 200) * length)
  }
  const title = pointed === null || thread === undefined ? undefined : threadTitle(thread)
  const half = vp.portrait ? 84 : title === undefined ? 130 : 220
  const count = pointed === null ? 0 : spans.filter((span) => runs(span, pointed)).length
  const time = { fontSize: vp.portrait ? 16 : clamp(17, vp.w * 0.016, 26), fontWeight: 700 }
  const hours = (value: number) => value.toLocaleString(locale, { maximumFractionDigits: value < 10 ? 1 : 0 })
  return (
    <Slide
      vp={vp}
      title={
        <>
          Your agents did <Key>{hours(agentHours)} hours</Key> of work without you.
        </>
      }
      line={
        <>
          You sent no prompts for {hours(Math.round(length / HOUR_MS))} hours. Up to{' '}
          {format.count(lanes.length, locale)} agents kept working.
        </>
      }
    >
      <div
        style={{
          position: 'relative',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          marginBottom: 12,
        }}
      >
        <Label vp={vp} strong style={{ ...time, opacity: pointed === null ? 1 : 0.4 }}>
          {clock(startedAt)}
        </Label>
        <Label vp={vp} strong style={{ ...time, opacity: pointed === null ? 1 : 0.4 }}>
          {clock(endedAt)}
        </Label>
        {pointed === null ? null : (
          <Label
            vp={vp}
            strong
            style={{
              ...time,
              position: 'absolute',
              left: `clamp(${half}px, ${place(pointed)}%, calc(100% - ${half}px))`,
              maxWidth: half * 2,
              boxSizing: 'border-box',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              padding: '0.24em 0.6em',
              borderRadius: 999,
              background: 'var(--hg-ink)',
              color: 'var(--hg-bg)',
              transform: 'translateX(-50%)',
              fontVariantNumeric: 'tabular-nums',
              pointerEvents: 'none',
            }}
          >
            {title ?? (
              <>
                {clock(pointed)},{' '}
                <Plural n={count} one={<>{format.count(count, locale)} agent</>}>
                  {format.count(count, locale)} agents
                </Plural>
              </>
            )}
          </Label>
        )}
      </div>
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: pointing only shows a detail of a picture that is already explained in words. */}
      <div
        role="img"
        aria-label="When each agent worked"
        style={{
          position: 'relative',
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
        }}
        onPointerMove={(event) => {
          if (event.pointerType === 'mouse') read(event)
        }}
        onPointerLeave={() => setPointed(null)}
        onClick={read}
      >
        {/* One reveal for all of them: a busy break has thousands of runs, too many to animate each. */}
        <div
          className="wr-reveal"
          style={{
            flex: 1,
            minHeight: 0,
            display: 'flex',
            flexDirection: 'column',
            animationDuration: `${AWAY_TIME}ms`,
            animationTimingFunction: 'linear',
            ...d(SWEEP_DELAY),
          }}
        >
          {lanes.map((lane) => (
            <div
              key={`${lane[0]!.startedAt} ${lane[0]!.threadId}`}
              style={{ position: 'relative', flex: 1, minHeight: 0, maxHeight: 84 }}
            >
              {lane.map((span) => (
                <span
                  key={span.startedAt}
                  data-thread={span.threadId}
                  style={{
                    position: 'absolute',
                    top: '9%',
                    bottom: '9%',
                    left: `${place(span.startedAt)}%`,
                    width: `max(3px, calc(${place(span.endedAt) - place(span.startedAt)}% - 2px))`,
                    borderRadius: 4,
                    background: THREAD_COLORS[threads.indexOf(span.threadId) % THREAD_COLORS.length],
                    opacity:
                      pointed === null || (title === undefined ? runs(span, pointed) : span.threadId === thread)
                        ? 1
                        : 0.22,
                    transition: 'opacity 140ms ease-out',
                  }}
                />
              ))}
            </div>
          ))}
        </div>
        {pointed === null ? null : (
          <div
            aria-hidden="true"
            style={{
              position: 'absolute',
              top: -6,
              bottom: 0,
              left: `${place(pointed)}%`,
              width: 2,
              background: 'var(--hg-ink)',
              pointerEvents: 'none',
            }}
          />
        )}
      </div>
      <div style={{ marginTop: 14 }}>
        <Label vp={vp}>{new Intl.DateTimeFormat(locale, { month: 'long', day: 'numeric' }).format(startedAt)}</Label>
      </div>
    </Slide>
  )
}
