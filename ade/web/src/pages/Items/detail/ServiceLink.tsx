import type { ComponentProps } from 'react'
import { Button } from '@/components/shadcn/button'
import { useItemActions } from './item-actions'

/** Only what a browser opens as a page; a check can name any address. */
export function webUrl(url: string | null | undefined): string | null {
  return url && /^https?:\/\//i.test(url) ? url : null
}

/** A button that opens the item, or something of it, on its service. */
export function ServiceLink({
  url,
  children,
  ...props
}: Omit<ComponentProps<typeof Button>, 'render' | 'nativeButton'> & {
  url?: string
}) {
  const { answer } = useItemActions()
  const href = webUrl(url ?? answer.item.url)
  if (!href) return null
  return (
    <Button
      {...props}
      nativeButton={false}
      render={<a href={href} target="_blank" rel="noopener noreferrer" />}
    >
      {children}
    </Button>
  )
}
