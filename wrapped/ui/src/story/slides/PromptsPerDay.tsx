// After T3 Code's `slides.tsx`: see NOTICE.

import type { Report, Trend } from '../../../../src/report/types'
import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { Axis, barLabel, Count, Key, Label, periodName, Slide } from '../parts'
import { clamp, d, type Vp } from '../stage'

/** A day's prompts as a stack of blocks, one stack per period. They drop in one by one. */
export function PromptStacks({
  trend,
  report,
  vp,
  marked,
}: {
  readonly trend: Trend
  readonly report: Report
  readonly vp: Vp
  readonly marked: ReadonlySet<number>
}) {
  const locale = useLocale()
  const most = Math.max(1, Math.round(trend.bars[trend.peak]!.value!))
  // Thinner blocks than this read as a solid bar, so a block stands for more prompts.
  const room = Math.max(8, Math.floor((vp.h * 0.42) / (vp.portrait ? 8 : 8.4)))
  const each = [1, 2, 5, 10, 20, 50, 100].find((size) => most / size <= room) ?? 200
  const rows = Math.max(1, Math.ceil(most / each))
  const last = Math.max(1, trend.bars.length - 1)
  return (
    <>
      <div
        style={{
          flex: 1,
          minHeight: 0,
          display: 'flex',
          gap: vp.portrait ? 5 : clamp(6, vp.w * 0.008, 14),
          paddingTop: vp.portrait ? 28 : 42,
        }}
      >
        {trend.bars.map(({ start, value }, column) => {
          const prompts = value === null ? 0 : Math.max(1, Math.round(value))
          const blocks = Math.ceil(prompts / each)
          const strong = marked.has(column)
          const landed = 180 + column * 85 + blocks * 16
          return (
            <div key={start} style={{ position: 'relative', flex: 1, minWidth: 0 }}>
              {Array.from({ length: blocks }, (_, row) => (
                <span
                  key={row}
                  className="wr-block"
                  style={{
                    position: 'absolute',
                    left: 0,
                    right: 0,
                    bottom: `${(row / rows) * 100}%`,
                    height: `calc(${100 / rows}% - ${rows > 24 ? 2.5 : 4}px)`,
                    borderRadius: vp.portrait ? 2.5 : 4,
                    background: strong
                      ? 'var(--hg-accent)'
                      : `color-mix(in srgb,var(--hg-ink) ${Math.round(26 + (column / last) * 34)}%,var(--hg-bg))`,
                    ...d(180 + column * 85 + row * 16),
                  }}
                />
              ))}
              {value !== null && (strong || !vp.portrait) ? (
                <span
                  className="hz-fade"
                  style={{
                    position: 'absolute',
                    left: '-50%',
                    right: '-50%',
                    bottom: `calc(${(blocks / rows) * 100}% + 6px)`,
                    textAlign: 'center',
                    lineHeight: 1,
                    ...d(landed + 180),
                  }}
                >
                  <Label
                    vp={vp}
                    strong={strong}
                    style={
                      strong
                        ? {
                            fontSize: vp.portrait ? 20 : clamp(22, vp.w * 0.022, 38),
                            fontWeight: 700,
                            letterSpacing: '-0.045em',
                          }
                        : undefined
                    }
                  >
                    {format.count(prompts, locale)}
                  </Label>
                </span>
              ) : null}
            </div>
          )
        })}
      </div>
      <Axis vp={vp} labels={trend.bars.map(({ start }) => barLabel(start, report, locale))} strong={marked} />
      <div className="hz-fade" style={{ marginTop: 8, ...d(1300) }}>
        <Label vp={vp} style={{ whiteSpace: 'normal' }}>
          {each === 1 ? (
            <>Each block is one prompt on an average day.</>
          ) : (
            <>Each block is {format.count(each, locale)} prompts on an average day.</>
          )}
        </Label>
      </div>
    </>
  )
}

export function PromptsPerDaySlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const trend = report.promptsPerDay!
  const value = (index: number) => Math.max(1, Math.round(trend.bars[index]!.value!))
  const { changedFrom, latest, peak } = trend
  return (
    <Slide
      vp={vp}
      title={
        changedFrom === null ? (
          <>
            At your peak you sent <Key>{format.count(value(peak), locale)} prompts</Key> a day.
          </>
        ) : (
          <>
            You went from{' '}
            <Key>
              {format.count(value(changedFrom), locale)} to{' '}
              <Count to={value(latest)} ms={320} dur={1100} fmt={(shown) => format.count(Math.round(shown), locale)} />
            </Key>{' '}
            {Math.round(value(latest)) === 1 ? 'prompt' : 'prompts'} a day.
          </>
        )
      }
      line={
        changedFrom === null ? (
          <>
            That was <b>{periodName(trend.bars[peak]!.start, report, locale)}</b>.
          </>
        ) : (
          <>
            From {periodName(trend.bars[changedFrom]!.start, report, locale)} to{' '}
            {periodName(trend.bars[latest]!.start, report, locale)}.
          </>
        )
      }
    >
      <PromptStacks
        trend={trend}
        report={report}
        vp={vp}
        marked={new Set(changedFrom === null ? [peak] : [changedFrom, latest])}
      />
    </Slide>
  )
}
