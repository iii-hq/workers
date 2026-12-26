// After T3 Code's `slides.tsx`: see NOTICE.

import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { Key, Label, Slide } from '../parts'
import { formatHourLabel } from '../scene'
import { clamp, d, smoothPath } from '../stage'

export const SUNSET = [
  ['0%', '#4C1D95'],
  ['25%', '#6D28D9'],
  ['45%', '#BE123C'],
  ['62%', '#EA580C'],
  ['76%', '#FBBF24'],
  ['88%', '#EA580C'],
  ['100%', '#4C1D95'],
] as const

export function HoursSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const { prompts, busiest, quiet } = report.hours!
  const most = Math.max(...prompts)
  const hour = (at: number) => formatHourLabel(at % 24, locale)
  const x = (at: number) => (at / 24) * 1000
  const points = [
    [0, prompts[23]!] as const,
    ...prompts.map((value, at) => [at + 0.5, value] as const),
    [24, prompts[0]!] as const,
  ].map(([at, value]) => [x(at), 1000 - Math.max(6, (value / most) * 830)] as const)
  const curve = smoothPath(points)
  // A stretch over midnight is drawn at both ends.
  const bands = quiet
    ? quiet.from + quiet.length > 24
      ? [
          [quiet.from, 24],
          [0, quiet.from + quiet.length - 24],
        ]
      : [[quiet.from, quiet.from + quiet.length]]
    : []
  return (
    <Slide
      vp={vp}
      bleed
      title={
        quiet ? (
          <>
            You barely prompt from{' '}
            <Key>
              {hour(quiet.from)} to {hour(quiet.from + quiet.length)}
            </Key>
            .
          </>
        ) : (
          <>
            <Key>{hour(busiest)}</Key> is your hour.
          </>
        )
      }
      line={
        quiet ? (
          <>
            You’re busiest at <b>{hour(busiest)}</b>.
          </>
        ) : prompts.every((count) => count > 0) ? (
          <>There’s no time of day you don’t prompt.</>
        ) : null
      }
    >
      <div
        style={{
          position: 'relative',
          flex: 1,
          minHeight: 0,
          borderBottom: '4px solid var(--hg-ink)',
        }}
      >
        {bands.map(([start, end]) => (
          <div
            key={start}
            className="hz-fade"
            style={{
              position: 'absolute',
              top: 0,
              bottom: 0,
              left: `${(start! / 24) * 100}%`,
              width: `${((end! - start!) / 24) * 100}%`,
              background: 'rgba(194,65,12,.1)',
              ...d(520),
            }}
          />
        ))}
        <svg
          viewBox="0 0 1000 1000"
          preserveAspectRatio="none"
          aria-hidden="true"
          className="hz-growy"
          style={{ position: 'absolute', inset: 0, width: '100%', height: '100%', ...d(180) }}
        >
          <defs>
            <linearGradient id="wrapped-day" x1="0" x2="1" y1="0" y2="0">
              {SUNSET.map(([offset, color]) => (
                <stop key={offset} offset={offset} stopColor={color} />
              ))}
            </linearGradient>
          </defs>
          <path d={`${curve} V1000 H0 Z`} fill="url(#wrapped-day)" />
        </svg>
        <div
          className="hz-fade"
          style={{
            position: 'absolute',
            top: 0,
            bottom: 0,
            left: `${((busiest + 0.5) / 24) * 100}%`,
            ...d(760),
          }}
        >
          <span
            style={{
              position: 'absolute',
              top: 0,
              left: '50%',
              transform: `translateX(${busiest > 20 ? '-100%' : busiest < 3 ? '0' : '-50%'})`,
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
              {hour(busiest)}
            </Label>
          </span>
          <span
            style={{
              position: 'absolute',
              top: vp.portrait ? 24 : 34,
              bottom: 0,
              left: -1.5,
              width: 3,
              background: 'var(--hg-ink)',
            }}
          />
        </div>
      </div>
      <div style={{ position: 'relative', height: 28, flex: 'none' }}>
        {(vp.portrait ? [6, 12, 18] : [3, 6, 9, 12, 15, 18, 21]).map((at) => (
          <span
            key={at}
            style={{
              position: 'absolute',
              top: 10,
              left: `${(at / 24) * 100}%`,
              transform: 'translateX(-50%)',
            }}
          >
            <Label vp={vp}>{hour(at)}</Label>
          </span>
        ))}
      </div>
    </Slide>
  )
}
