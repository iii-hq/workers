'use client'

import { usePathname } from 'next/navigation'
import type { ReactNode } from 'react'
import { SiteLink } from './site-link'

/**
 * A navigation link that knows it is the current page. `href` is site-relative (`/chart`); with `within`, a page
 * under it (`/dashboards/coffee`) or any of the paths given counts too.
 */
export function NavLink({
  href,
  children,
  className,
  within,
}: {
  href: string
  children: ReactNode
  className?: string
  within?: boolean | string[]
}) {
  const path = usePathname()
  const active =
    path === href ||
    (within === true && path.startsWith(`${href}/`)) ||
    (Array.isArray(within) && within.includes(path))
  return (
    <SiteLink href={href} className={className} aria-current={active ? 'page' : undefined}>
      {children}
    </SiteLink>
  )
}
