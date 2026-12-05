'use client'

import Link from 'next/link'
import { usePathname } from 'next/navigation'
import type { ReactNode } from 'react'

/** A navigation link that knows it is the current page. `href` is site-relative (`/chart`). */
export function NavLink({ href, children, className }: { href: string; children: ReactNode; className?: string }) {
  const path = usePathname()
  const active = path === href || (href !== '/' && path === `${href}/`)
  return (
    <Link href={href} className={className} aria-current={active ? 'page' : undefined} prefetch={false}>
      {children}
    </Link>
  )
}
