// After T3 Code's `slides.tsx`: see NOTICE.

import { familyColor, Logo } from '../families'
import * as format from '../format'
import { useLocale } from '../format'
import type { SlideProps } from '../looks'
import { DAY_MS, Label, labelSize, Named, Passed, Plural, Slide, WITH_LOGO } from '../parts'
import { clamp, d, type Vp } from '../stage'

export const SWEEP_DELAY = 350

export const SWEEP = 2300

export const modelColumn = (vp: Vp) => clamp(176, vp.w * 0.2, 320)

export function MainModelSlide({ report, vp }: SlideProps) {
  const locale = useLocale()
  const { days, ranking } = report.mainModel!
  const [top, second] = ranking
  const rows = ranking.slice(0, vp.h < 620 ? 4 : vp.portrait ? 6 : 5)
  const first = Date.parse(days[0]!.day)
  const span = Math.round((Date.parse(days.at(-1)!.day) - first) / DAY_MS) + 1
  const tied = second?.days === top!.days
  const placeOf = (day: string) => Math.round((Date.parse(day) - first) / DAY_MS) / span
  const marksOf = (name: string) => days.filter((entry) => entry.model === name).map(({ day }) => placeOf(day))
  return (
    <Slide
      vp={vp}
      title={
        <>
          <Named family={top!.model.family} long>
            {top!.model.name}
          </Named>{' '}
          was your main model for{' '}
          <Plural n={top!.days} one={<>{format.count(top!.days, locale)} day</>}>
            <Passed marks={marksOf(top!.model.name)} delay={SWEEP_DELAY} duration={SWEEP} zeros /> days
          </Plural>
          .
        </>
      }
      line={
        tied ? (
          <>
            So was <b>{second!.model.name}</b>.
          </>
        ) : null
      }
    >
      <div
        style={{
          flex: 1,
          minHeight: 0,
          display: 'flex',
          flexDirection: 'column',
          gap: vp.portrait ? 12 : clamp(8, vp.h * 0.016, 18),
        }}
      >
        {rows.map(({ model }) => {
          const color = familyColor(model.family, false)
          return (
            <div
              key={model.name}
              style={{
                flex: 1,
                minHeight: 0,
                display: 'flex',
                flexDirection: vp.portrait ? 'column' : 'row',
                alignItems: vp.portrait ? 'stretch' : 'center',
                gap: vp.portrait ? 5 : 20,
              }}
            >
              <div
                style={{
                  display: 'flex',
                  justifyContent: 'space-between',
                  gap: 12,
                  width: vp.portrait ? undefined : modelColumn(vp),
                  flex: 'none',
                }}
              >
                <Label vp={vp} strong style={{ ...WITH_LOGO, fontSize: labelSize(vp) + (vp.portrait ? 1 : 3) }}>
                  <Logo family={model.family} style={{ alignSelf: 'center', color }} />
                  {model.name}
                </Label>
                <Label vp={vp} style={{ fontSize: labelSize(vp) + (vp.portrait ? 1 : 3) }}>
                  <Passed marks={marksOf(model.name)} delay={SWEEP_DELAY} duration={SWEEP} />
                </Label>
              </div>
              <div
                style={{
                  position: 'relative',
                  flex: 1,
                  minHeight: 0,
                  alignSelf: 'stretch',
                  borderRadius: 6,
                  overflow: 'hidden',
                  background: 'rgba(16,20,42,.08)',
                }}
              >
                {days
                  .filter((entry) => entry.model === model.name)
                  .map(({ day }) => {
                    const at = Math.round((Date.parse(day) - first) / DAY_MS)
                    return (
                      <span
                        key={day}
                        className="wr-day"
                        style={{
                          position: 'absolute',
                          top: 0,
                          bottom: 0,
                          left: `${(at / span) * 100}%`,
                          width: `calc(${100 / span}% + 0.6px)`,
                          background: color,
                          ...d(SWEEP_DELAY + Math.round((at / span) * SWEEP)),
                        }}
                      />
                    )
                  })}
              </div>
            </div>
          )
        })}
      </div>
      <div
        style={{
          display: 'flex',
          flex: 'none',
          justifyContent: 'space-between',
          marginTop: 10,
          marginLeft: vp.portrait ? 0 : modelColumn(vp) + 20,
        }}
      >
        <Label vp={vp}>{format.shortDay(days[0]!.day, locale)}</Label>
        <Label vp={vp}>{format.shortDay(days.at(-1)!.day, locale)}</Label>
      </div>
    </Slide>
  )
}
