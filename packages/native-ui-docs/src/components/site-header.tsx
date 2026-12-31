import { COMPONENT_PAGES } from '@/lib/docs'
import { LivingMark } from './figure'
import { MobileNav } from './mobile-nav'
import { NavLink } from './nav-link'
import { SidebarNav } from './sidebar'
import { SiteLink } from './site-link'
import { ThemeToggle } from './theme-toggle'

const LINKS: { href: string; title: string; within?: boolean | string[] }[] = [
  { href: '/catalog', title: 'Components', within: COMPONENT_PAGES.map((p) => `/${p.slug}`) },
  { href: '/dashboards', title: 'Dashboards', within: true },
  { href: '/workers', title: 'Workers' },
  { href: '/playground', title: 'Playground' },
  { href: '/start', title: 'Docs', within: ['/api', '/examples', '/icons', '/protocol'] },
]

export function SiteHeader() {
  return (
    <header className="site-header">
      <div className="site-header-inner">
        <a href="https://iii.dev" className="brand-mark" aria-label="iii">
          <LivingMark />
        </a>
        <SiteLink href="/" className="brand-name">
          components
        </SiteLink>
        <nav className="header-nav desktop-only" aria-label="Site">
          {LINKS.map((l) => (
            <NavLink key={l.href} href={l.href} className="header-link" within={l.within}>
              {l.title}
            </NavLink>
          ))}
        </nav>
        <div className="header-actions">
          <ThemeToggle />
          <MobileNav>
            <SidebarNav />
          </MobileNav>
        </div>
      </div>
    </header>
  )
}
