// After T3 Code's `slides.tsx`: see NOTICE.

import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { DAY_MS, Key, Label, Plural, Slide, Total } from '../parts'
import { d } from '../stage'

export function FirstPromptsSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const since = report.since!
  const last = Date.parse(report.daily.at(-1)!.day)
  // A line for each day of a week at least, so one or two days are not giant blocks.
  const from = Math.min(Date.parse(since), last - 6 * DAY_MS)
  const days = Math.round((last - from) / DAY_MS) + 1
  // One line per day gets thinner than a pixel on a phone, so days share a line there.
  const lines = Math.min(days, Math.floor(vp.w / (vp.portrait ? 4 : 5)))
  const heights = Array.from({ length: lines }, () => 0)
  const lineOf = (day: string) => Math.floor((Math.round((Date.parse(day) - from) / DAY_MS) * lines) / days)
  for (const { day, prompts } of report.daily) {
    heights[lineOf(day)] = Math.max(heights[lineOf(day)]!, prompts)
  }
  const most = Math.max(...heights)
  return (
    <Slide
      vp={vp}
      bleed
      title={
        <>
          <Key>
            <Total value={report.prompts} />{' '}
            <Plural n={report.prompts} one="prompt">
              prompts
            </Plural>
          </Key>{' '}
          {/* The rest of January adds nothing to the year that ended. */}
          {report.year < new Date().getFullYear() ? `in ${report.year}` : `since ${format.longDay(since, locale)}`}.
        </>
      }
    >
      <div
        aria-hidden="true"
        style={{
          flex: 1,
          minHeight: 0,
          display: 'flex',
          alignItems: 'flex-end',
          gap: vp.portrait ? 1.5 : 2,
          borderBottom: '4px solid var(--hg-ink)',
        }}
      >
        {heights.map((value, index) => (
          <span
            key={index}
            className="hz-growy"
            style={{
              flex: 1,
              height: value === 0 ? 0 : `${Math.max(1.5, (value / most) ** 0.75 * 100)}%`,
              background: index === lineOf(since) ? 'var(--hg-accent)' : 'var(--hg-ink)',
              ...d(200 + Math.round((index / lines) * 420)),
            }}
          />
        ))}
      </div>
      <div
        className="hz-fade"
        style={{
          display: 'flex',
          justifyContent: 'space-between',
          padding: `10px ${vp.m}px 0`,
          ...d(700),
        }}
      >
        {from === Date.parse(since) ? (
          <Label vp={vp} strong style={{ color: 'var(--hg-accent)' }}>
            {format.shortDay(since, locale)}
          </Label>
        ) : (
          <Label vp={vp}>{format.shortDay(from, locale)}</Label>
        )}
        <Label vp={vp}>{format.shortDay(last, locale)}</Label>
      </div>
    </Slide>
  )
}
