// After T3 Code's `slides.tsx`: see NOTICE.

import type { Family } from '../../../../src/report/types'
import { familyName, Logo } from '../families'
import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { Count, Key, Slide } from '../parts'
import { clamp, d } from '../stage'
import { CashStack } from './CashStack'

export function SpendSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const spend = report.spend!
  const columns = [
    ...spend.models.map(({ model, usd }) => ({
      key: model.name,
      family: model.family as Family | null,
      label: model.name,
      usd,
      share: usd / Math.max(1, spend.totalUsd),
    })),
    ...(spend.restUsd >= 1
      ? [
          {
            key: '__rest__',
            family: null,
            label: 'The rest',
            usd: spend.restUsd,
            share: spend.restUsd / Math.max(1, spend.totalUsd),
          },
        ]
      : []),
  ]
  const maxUsd = Math.max(1, ...columns.map((column) => column.usd))
  // Two rows need a tall phone. Any other pane has room for one.
  const twoRows = vp.portrait && vp.w < 440 && vp.h >= 680
  // The less tall it is, the lower the stacks, so that both rows stay under the sentence.
  const maxLayers = twoRows ? clamp(3, Math.round((vp.h - 560) / 14), 18) : vp.portrait ? 18 : 26
  // One stack alone would be as wide as the pane, and too tall for it.
  const across = `repeat(${vp.portrait ? Math.max(2, columns.length) : columns.length}, minmax(0, 1fr))`
  const lastDay = spend.until
  const periodLabel =
    lastDay > spend.since ? format.longDays(spend.since, lastDay, locale) : format.longDay(spend.since, locale)

  return (
    <Slide
      vp={vp}
      title={
        <>
          You ran at least{' '}
          <Key>
            <Count to={Math.round(spend.totalUsd)} fmt={(n) => format.dollars(n, locale)} />
          </Key>{' '}
          worth of agents.
        </>
      }
      line={
        spend.contrast && spend.peakDay ? (
          <>
            You prompted {familyName(spend.contrast.promptFamily)} most, but {familyName(spend.contrast.spendFamily)}{' '}
            was {format.percent(spend.contrast.spendShare, locale)} of the spend. Peak day:{' '}
            <b>{format.dollars(spend.peakDay.usd, locale)}</b> on {format.longDay(spend.peakDay.day, locale)}.
          </>
        ) : spend.peakDay ? (
          <>
            {periodLabel} at API prices. Peak day: <b>{format.dollars(spend.peakDay.usd, locale)}</b> on{' '}
            {format.longDay(spend.peakDay.day, locale)}.
          </>
        ) : (
          <>{periodLabel}, at API prices. Not what you paid.</>
        )
      }
    >
      <div
        style={{
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
          justifyContent: twoRows ? 'flex-end' : undefined,
        }}
      >
        {twoRows ? (
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(2, minmax(0, 1fr))',
              gap: '24px 16px',
              alignItems: 'end',
            }}
          >
            {columns.map((column, index) => {
              const layers = Math.max(3, Math.round((column.usd / maxUsd) * maxLayers))
              return (
                <div
                  key={column.key}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    justifyContent: 'flex-end',
                    minWidth: 0,
                  }}
                >
                  <div
                    className="hz-fade"
                    style={{
                      marginBottom: 6,
                      fontSize: 22,
                      fontWeight: 700,
                      letterSpacing: '-0.045em',
                      lineHeight: 1.05,
                      fontVariantNumeric: 'tabular-nums',
                      color: column.family === null ? 'var(--hg-dim)' : 'var(--hg-ink)',
                      ...d(340 + index * 90),
                    }}
                  >
                    {format.dollars(column.usd, locale)}
                  </div>
                  <div
                    className="hz-growy"
                    style={{
                      width: '100%',
                      borderBottom: '2px solid rgba(247,243,232,.2)',
                      paddingBottom: 2,
                      ...d(180 + index * 90),
                    }}
                  >
                    <CashStack id={String(index)} layers={layers} muted={column.family === null} />
                  </div>
                  <div
                    className="hz-fade"
                    style={{
                      display: 'flex',
                      alignItems: 'center',
                      gap: '0.35em',
                      paddingTop: 8,
                      fontSize: 13,
                      fontWeight: 600,
                      color: 'var(--hg-ink)',
                      whiteSpace: 'nowrap',
                      overflow: 'hidden',
                      textOverflow: 'ellipsis',
                      minWidth: 0,
                      ...d(420 + index * 70),
                    }}
                  >
                    {column.family && column.family !== 'other' ? (
                      <span style={{ color: 'var(--hg-accent)', display: 'inline-flex', flexShrink: 0 }}>
                        <Logo family={column.family} />
                      </span>
                    ) : null}
                    <span style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{column.label}</span>
                    <span style={{ color: 'var(--hg-dim)', fontWeight: 500, flexShrink: 0 }}>
                      {format.percent(column.share, locale)}
                    </span>
                  </div>
                </div>
              )
            })}
          </div>
        ) : (
          <>
            <div
              style={{
                flex: 1,
                minHeight: 0,
                display: 'grid',
                gridTemplateColumns: across,
                gap: clamp(18, vp.w * 0.026, 36),
                alignItems: 'end',
                borderBottom: '2px solid rgba(247,243,232,.2)',
                paddingBottom: 2,
              }}
            >
              {columns.map((column, index) => {
                const layers = Math.max(3, Math.round((column.usd / maxUsd) * maxLayers))
                return (
                  <div
                    key={column.key}
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      alignItems: 'flex-start',
                      justifyContent: 'flex-end',
                      minWidth: 0,
                    }}
                  >
                    <div
                      className="hz-fade"
                      style={{
                        marginBottom: 10,
                        fontSize: clamp(22, vp.w * 0.024, 38),
                        fontWeight: 700,
                        letterSpacing: '-0.045em',
                        lineHeight: 1.05,
                        fontVariantNumeric: 'tabular-nums',
                        color: column.family === null ? 'var(--hg-dim)' : 'var(--hg-ink)',
                        ...d(340 + index * 90),
                      }}
                    >
                      {format.dollars(column.usd, locale)}
                    </div>
                    <div
                      className="hz-growy"
                      style={{
                        width: '100%',
                        ...d(180 + index * 90),
                      }}
                    >
                      <CashStack id={String(index)} layers={layers} muted={column.family === null} />
                    </div>
                  </div>
                )
              })}
            </div>

            <div
              style={{
                display: 'grid',
                gridTemplateColumns: across,
                gap: clamp(18, vp.w * 0.026, 36),
                paddingTop: 14,
              }}
            >
              {columns.map((column, index) => (
                <div
                  key={column.key}
                  className="hz-fade"
                  style={{
                    display: 'flex',
                    // Narrow columns give the name lines of its own.
                    flexWrap: vp.portrait ? 'wrap' : undefined,
                    alignItems: 'center',
                    alignContent: 'flex-start',
                    gap: vp.portrait ? '0.15em 0.4em' : '0.4em',
                    fontSize: clamp(14, vp.w * 0.013, 20),
                    fontWeight: 600,
                    color: 'var(--hg-ink)',
                    whiteSpace: vp.portrait ? undefined : 'nowrap',
                    minWidth: 0,
                    ...d(420 + index * 70),
                  }}
                >
                  {column.family && column.family !== 'other' ? (
                    <span style={{ color: 'var(--hg-accent)', display: 'inline-flex', flexShrink: 0 }}>
                      <Logo family={column.family} />
                    </span>
                  ) : null}
                  <span
                    style={vp.portrait ? { order: 1, width: '100%' } : { overflow: 'hidden', textOverflow: 'ellipsis' }}
                  >
                    {column.label}
                  </span>
                  <span style={{ color: 'var(--hg-dim)', fontWeight: 500 }}>
                    {format.percent(column.share, locale)}
                  </span>
                </div>
              ))}
            </div>
          </>
        )}
      </div>
    </Slide>
  )
}
