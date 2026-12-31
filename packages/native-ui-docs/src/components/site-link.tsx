'use client'

import Link from 'next/link'
import { usePathname } from 'next/navigation'
import type { ComponentProps } from 'react'
import { BASE_PATH } from '@/lib/site'

/** The page whose content policy forbids every request but a provider's: it is entered and left by whole page loads. */
export const PLAYGROUND = '/playground'

/** A link of the site (`/chart`). */
export function SiteLink({
  href,
  prefetch = false,
  ...rest
}: Omit<ComponentProps<typeof Link>, 'href'> & { href: string }) {
  const path = usePathname()
  if (path === PLAYGROUND || href.startsWith(PLAYGROUND)) return <a href={`${BASE_PATH}${href}`} {...rest} />
  return <Link href={href} prefetch={prefetch} {...rest} />
}
