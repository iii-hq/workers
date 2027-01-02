// From T3 Code (MIT), see ade/NOTICE.
import { useEffect, useId, useRef, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { cn } from '@/lib/utils'
import type { ItemText } from '../types'
import { SaidText } from './SaidText'

/** As high as `max-h-60`. */
const HEIGHT = 240

/** A long text shows its start until the person wants all of it. */
export function CommentBody({
  text,
  className,
}: {
  text: ItemText
  className?: string
}) {
  const [open, setOpen] = useState(false)
  const [long, setLong] = useState(false)
  const inner = useRef<HTMLDivElement>(null)
  const id = useId()
  useEffect(() => {
    const node = inner.current
    if (!node || typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(([entry]) =>
      setLong(entry.contentRect.height > HEIGHT),
    )
    observer.observe(node)
    return () => observer.disconnect()
  }, [])
  return (
    <div className={cn('min-w-0', className)}>
      <div
        id={id}
        className={cn(
          !open && 'max-h-60 overflow-hidden',
          long && !open && 'mask-b-from-80%',
        )}
        // A link further down that gets the focus has to be seen.
        onFocusCapture={() => setOpen(true)}
      >
        <div ref={inner}>
          <SaidText text={text} />
        </div>
      </div>
      {long ? (
        <Button
          size="xs"
          variant="quiet"
          className="mt-1"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen(!open)}
        >
          {open ? 'Show less' : 'Show the full comment'}
        </Button>
      ) : null}
    </div>
  )
}
