import { BookOpen, Sparkles } from '@iii-workers/icons'
import { GROUPS, SINCE, slugOf } from '@/lib/catalog'
import { LOOK } from '@/lib/look'
import { NavLink } from './nav-link'

const SHOW = [
  { href: '/', title: 'Home' },
  { href: '/dashboards', title: 'Dashboards' },
  { href: '/workers', title: 'Workers' },
  { href: '/playground', title: 'Playground' },
]
const GUIDES = [
  { href: '/start', title: 'Getting started' },
  { href: '/catalog', title: 'Catalogue' },
  { href: '/api', title: 'The iii API' },
  { href: '/examples', title: 'Examples' },
  { href: '/icons', title: 'Icons' },
  { href: '/protocol', title: 'Protocol' },
]

function Links({ of }: { of: { href: string; title: string }[] }) {
  return (
    <ul>
      {of.map((g) => (
        <li key={g.href}>
          <NavLink href={g.href} className="nav-link">
            {g.title}
          </NavLink>
        </li>
      ))}
    </ul>
  )
}

/** The site's navigation: what there is to see, the guides, then every component by group, each in its colour. */
export function SidebarNav() {
  return (
    <nav className="sidebar-nav" aria-label="Documentation">
      <div className="nav-section mobile-only-block h-orange">
        <p className="nav-heading nav-heading-hue">
          <Sparkles size={15} aria-hidden />
          See it work
        </p>
        <Links of={SHOW} />
      </div>
      <div className="nav-section h-teal">
        <p className="nav-heading nav-heading-hue">
          <BookOpen size={15} aria-hidden />
          Guides
        </p>
        <Links of={GUIDES} />
      </div>
      {GROUPS.map((group) => {
        const look = LOOK[group.id]
        const Icon = look?.icon
        return (
          <div className={`nav-section h-${look?.hue ?? 'blue'}`} key={group.id}>
            <p className="nav-heading nav-heading-hue">
              {Icon ? <Icon size={15} aria-hidden /> : null}
              {group.title}
            </p>
            <ul>
              {group.types.map((t) => (
                <li key={t}>
                  <NavLink href={`/${slugOf(t)}`} className="nav-link">
                    {t}
                    {(SINCE[t] ?? 1) > 1 ? (
                      <span className="nav-since" title={`Added in catalogue ${SINCE[t]}`}>
                        v{SINCE[t]}
                      </span>
                    ) : null}
                  </NavLink>
                </li>
              ))}
            </ul>
          </div>
        )
      })}
    </nav>
  )
}
