'use client'

import { Menu, X } from '@iii-workers/icons'
import { usePathname } from 'next/navigation'
import { type ReactNode, useEffect, useState } from 'react'
import { createPortal } from 'react-dom'

/** The navigation on a narrow screen: a button that opens it over the page. */
export function MobileNav({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState(false)
  const path = usePathname()
  // biome-ignore lint/correctness/useExhaustiveDependencies: a navigation closes it
  useEffect(() => setOpen(false), [path])
  useEffect(() => {
    if (!open) return
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && setOpen(false)
    window.addEventListener('keydown', onKey)
    document.body.style.overflow = 'hidden'
    return () => {
      window.removeEventListener('keydown', onKey)
      document.body.style.overflow = ''
    }
  }, [open])
  return (
    <>
      <button
        type="button"
        className="icon-button mobile-only"
        aria-label={open ? 'Close the menu' : 'Open the menu'}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        {open ? <X size={18} aria-hidden /> : <Menu size={18} aria-hidden />}
      </button>
      {/* On the body: the header's backdrop filter would make it the box a fixed child fills. */}
      {open ? createPortal(<div className="mobile-nav">{children}</div>, document.body) : null}
    </>
  )
}
