import { GROUPS, SINCE, slugOf } from '@/lib/catalog'
import { NavLink } from './nav-link'

const GUIDES = [
  { href: '/', title: 'Overview' },
  { href: '/catalog', title: 'Catalogue' },
  { href: '/api', title: 'The iii API' },
  { href: '/examples', title: 'Examples' },
  { href: '/icons', title: 'Icons' },
  { href: '/protocol', title: 'Protocol' },
]

/** The site's navigation: the guides, then every component by group (with the catalogue that added it). */
export function SidebarNav() {
  return (
    <nav className="sidebar-nav" aria-label="Documentation">
      <div className="nav-section">
        <p className="nav-heading">Guides</p>
        <ul>
          {GUIDES.map((g) => (
            <li key={g.href}>
              <NavLink href={g.href} className="nav-link">
                {g.title}
              </NavLink>
            </li>
          ))}
        </ul>
      </div>
      {GROUPS.map((group) => (
        <div className="nav-section" key={group.id}>
          <p className="nav-heading">{group.title}</p>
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
      ))}
    </nav>
  )
}
