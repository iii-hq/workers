import Link from 'next/link'
import { IiiLogo } from './logo'
import { MobileNav } from './mobile-nav'
import { NavLink } from './nav-link'
import { SidebarNav } from './sidebar'
import { ThemeToggle } from './theme-toggle'

const LINKS = [
  { href: '/', title: 'Docs' },
  { href: '/catalog', title: 'Components' },
  { href: '/api', title: 'API' },
  { href: '/icons', title: 'Icons' },
  { href: '/protocol', title: 'Protocol' },
]

export function SiteHeader() {
  return (
    <header className="site-header">
      <div className="site-header-inner">
        <a href="https://iii.dev" className="brand-mark" aria-label="iii">
          <IiiLogo className="logo" />
        </a>
        <span className="brand-slash" aria-hidden>
          /
        </span>
        <Link href="/" className="brand-name" prefetch={false}>
          components
        </Link>
        <nav className="header-nav desktop-only" aria-label="Site">
          {LINKS.map((l) => (
            <NavLink key={l.href} href={l.href} className="header-link">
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
