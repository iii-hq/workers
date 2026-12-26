// After T3 Code's `slides.tsx`: see NOTICE.

import type { Family } from '../../../../src/report/types'
import { FAMILIES, familyColor, familyLogo, familyName, Logo, leadingFamily, shownFamilies } from '../families'
import * as format from '../format'
import { useLocale } from '../format'
import { familyStory, type SlideProps } from '../looks'
import { Axis, barLabel, Label, Named, Plural, Slide } from '../parts'
import { clamp, d } from '../stage'

export function FamiliesSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const families = report.families!
  const { first, switches, leaders } = familyStory(families)!
  const name = (family: Family) => (
    <Named family={family} dark>
      {familyName(family)}
    </Named>
  )
  const roomy = (vp.w - vp.m * 2) / families.length > 46
  const key = vp.portrait ? 17 : clamp(18, vp.w * 0.0185, 32)
  return (
    <Slide
      vp={vp}
      title={
        leaders.length < 2 ? (
          <>You stuck with {name(first)}.</>
        ) : switches.length === 1 ? (
          <>
            {name(leaders[0]!)} or {name(leaders[1]!)}? You switched once.
          </>
        ) : switches.length === 2 ? (
          <>
            {name(leaders[0]!)} or {name(leaders[1]!)}? You switched twice.
          </>
        ) : (
          <>
            {name(leaders[0]!)} or {name(leaders[1]!)}? You switched{' '}
            <Plural n={switches.length} one={<>{format.count(switches.length, locale)} time</>}>
              {format.count(switches.length, locale)} times
            </Plural>
            .
          </>
        )
      }
    >
      <div
        className="hz-fade"
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          gap: vp.portrait ? '4px 16px' : '8px 28px',
          marginBottom: vp.portrait ? 14 : 20,
          ...d(420),
        }}
      >
        {shownFamilies(families).map((family) => (
          <span
            key={family}
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: '0.4em',
              fontSize: key,
              color: familyColor(family, true),
            }}
          >
            {familyLogo(family) === null ? (
              <span
                style={{
                  width: '0.7em',
                  height: '0.7em',
                  borderRadius: 4,
                  background: 'currentColor',
                }}
              />
            ) : (
              <Logo family={family} />
            )}
            <Label vp={vp} strong style={{ fontSize: key, letterSpacing: '-0.025em' }}>
              {family === 'other' ? 'Others' : familyName(family)}
            </Label>
          </span>
        ))}
      </div>
      <div style={{ flex: 1, minHeight: 0, display: 'flex', gap: vp.portrait ? 4 : 8 }}>
        {families.map(({ start, shares }, index) => {
          const lead = shares && leadingFamily(shares)
          return (
            <div
              key={start}
              className="hz-growy"
              style={{
                flex: 1,
                minWidth: 0,
                display: 'flex',
                flexDirection: 'column-reverse',
                gap: 3,
                ...d(220 + index * 40),
              }}
            >
              {shares
                ? FAMILIES.filter((family) => shares[family]).map((family) => (
                    <span
                      key={family}
                      style={{
                        flex: `${shares[family]} 0 0`,
                        minHeight: 2,
                        borderRadius: vp.portrait ? 4 : 7,
                        background: familyColor(family, true),
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        overflow: 'hidden',
                      }}
                    >
                      {roomy && family === lead && shares[family]! >= 0.16 ? (
                        <Label vp={vp} style={{ color: '#14161D', fontWeight: 700 }}>
                          {format.percent(shares[family]!, locale)}
                        </Label>
                      ) : null}
                    </span>
                  ))
                : null}
            </div>
          )
        })}
      </div>
      <Axis vp={vp} labels={families.map(({ start }) => barLabel(start, report, locale))} />
    </Slide>
  )
}
