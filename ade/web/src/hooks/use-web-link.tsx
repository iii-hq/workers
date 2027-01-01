/**
 * What a link to the web in a chat does, and a row or a pill that stands for
 * one. `lib/open-link.ts` decides which browser it opens in; the right mouse
 * button offers both.
 */

import { Copy, ExternalLink, Globe } from '@iii-workers/icons'
import {
  type MouseEvent,
  type ReactNode,
  useCallback,
  useRef,
  useState,
} from 'react'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
} from '@/components/shadcn/dropdown-menu'
import { copyTextToClipboard } from '@/lib/clipboard'
import {
  canOpenInIii,
  linkOpensIn,
  openInIii,
  openInOwn,
} from '@/lib/open-link'

interface MenuPlace {
  link: HTMLElement
  x: number
  y: number
  open: boolean
}

export interface WebLinkHandlers {
  onClick: (event: MouseEvent<HTMLElement>) => void
  onAuxClick: (event: MouseEvent<HTMLElement>) => void
  onContextMenu: (event: MouseEvent<HTMLElement>) => void
}

/**
 * Handlers for an element that opens `url`, and the menu to render beside it.
 * An `<a href target="_blank">` keeps doing by itself what the browser does
 * with it; for anything else the page opens the window.
 */
export function useWebLink(url: string): {
  handlers: WebLinkHandlers
  menu: ReactNode
} {
  const [place, setPlace] = useState<MenuPlace | null>(null)
  const linkRef = useRef<HTMLElement | null>(null)

  const onClick = useCallback(
    (event: MouseEvent<HTMLElement>) => {
      if (event.defaultPrevented) return
      const target = linkOpensIn(url, event)
      // The browser opens its own links by itself, but Chrome downloads the
      // page of one clicked with Alt.
      if (
        target === 'own' &&
        event.currentTarget instanceof HTMLAnchorElement &&
        !(event.altKey && /^https?:/i.test(url))
      )
        return
      event.preventDefault()
      if (target === 'iii') openInIii(url)
      else openInOwn(url)
    },
    [url],
  )
  const onAuxClick = useCallback(
    (event: MouseEvent<HTMLElement>) => {
      if (event.button !== 1 || event.defaultPrevented) return
      if (event.currentTarget instanceof HTMLAnchorElement) return
      event.preventDefault()
      openInOwn(url)
    },
    [url],
  )
  const onContextMenu = useCallback(
    (event: MouseEvent<HTMLElement>) => {
      // With Shift, and under a held finger, the browser's own menu stays.
      const touch =
        (event.nativeEvent as Partial<PointerEvent>).pointerType === 'touch'
      if (event.shiftKey || touch || event.defaultPrevented) return
      if (!canOpenInIii(url)) return
      event.preventDefault()
      const link = event.currentTarget
      const box = link.getBoundingClientRect()
      // The menu key has no pointer: the menu goes under the link.
      const pointer = event.clientX !== 0 || event.clientY !== 0
      linkRef.current = link
      setPlace({
        link,
        x: pointer ? event.clientX : box.left,
        y: pointer ? event.clientY : box.bottom,
        open: true,
      })
    },
    [url],
  )

  const menu = place ? (
    <DropdownMenu
      open={place.open}
      onOpenChange={(open) => setPlace((at) => (at ? { ...at, open } : at))}
    >
      <DropdownMenuContent
        aria-label={`Open ${url}`}
        anchor={{
          contextElement: place.link,
          getBoundingClientRect: () => new DOMRect(place.x, place.y, 0, 0),
        }}
        sideOffset={2}
        finalFocus={linkRef}
        // React hands events of the menu to the link it is rendered beside.
        onClick={(event) => event.stopPropagation()}
      >
        <DropdownMenuItem onClick={() => openInIii(url)}>
          <Globe aria-hidden />
          Open in iii's browser
        </DropdownMenuItem>
        <DropdownMenuItem onClick={() => openInOwn(url)}>
          <ExternalLink aria-hidden />
          Open in your browser
        </DropdownMenuItem>
        <DropdownMenuItem onClick={() => void copyTextToClipboard(url)}>
          <Copy aria-hidden />
          Copy link
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  ) : null

  return { handlers: { onClick, onAuxClick, onContextMenu }, menu }
}
