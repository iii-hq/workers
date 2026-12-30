import { bundleOf, type Dashboard } from '@/lib/dashboards'
import { Live } from './live'
import { SiteLink } from './site-link'

/** A dashboard as a card of its colour, running in it: the whole card opens its page. */
export function DashCard({ of: d }: { of: Dashboard }) {
  const Icon = d.icon
  const width = d.card === 'wide' ? 1180 : d.card === 'half' ? 1000 : 390
  return (
    <li className={`dash-card h-${d.hue}`} data-size={d.card}>
      <div className="dash-words">
        <Icon size={24} aria-hidden />
        <h3>
          <SiteLink href={`/dashboards/${d.id}`}>{d.name}</SiteLink>
        </h3>
        <p>{d.line}</p>
      </div>
      <div className="dash-scene" aria-hidden>
        <Live bundle={bundleOf(d)} width={width} narrow={390} wide={!!d.card} still />
      </div>
    </li>
  )
}
