import { DashCard } from '@/components/dash-card'
import { ProgressBar, type Stop } from '@/components/progress-bar'
import { Section } from '@/components/section'
import { DASHBOARDS, SECTIONS } from '@/lib/dashboards'
import { guide } from '@/lib/docs'
import { metadataOf } from '@/lib/metadata'
import { BASE_PATH } from '@/lib/site'

const page = guide('dashboards')

export const metadata = metadataOf(page)

const HUES = ['purple', 'orange', 'green', 'pink'] as const
const STOPS: Stop[] = SECTIONS.map((s, i) => ({ id: s.id, title: s.title, hue: HUES[i % HUES.length] as Stop['hue'] }))

export default function Dashboards() {
  return (
    <div className="has-bar">
      <header className="top">
        <h1 className="pixel top-title">Dashboards for every kind of day</h1>
        <p className="sec-lead">
          {DASHBOARDS.length} whole screens, all of them running. The numbers are made up. Open one to press things, to
          pull its window, and to take its source.
        </p>
      </header>
      {SECTIONS.map((s) => (
        <Section key={s.id} id={s.id} title={s.title} lead={s.line} className="sec-tight">
          <ul className="dash-grid">
            {DASHBOARDS.filter((d) => d.section === s.id).map((d) => (
              <DashCard key={d.id} of={d} />
            ))}
          </ul>
        </Section>
      ))}
      <ProgressBar stops={STOPS} end={{ title: 'Ask for your own', href: `${BASE_PATH}/playground` }} />
    </div>
  )
}
