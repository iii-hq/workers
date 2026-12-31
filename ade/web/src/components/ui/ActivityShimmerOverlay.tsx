/**
 * Copied from T3 Code (`apps/web/src/components/chat/TimelineRowParts.tsx`).
 * Copyright (c) 2026 T3 Tools Inc., MIT License; see ade/THIRD_PARTY_NOTICES.md.
 */
import type { ReactNode } from 'react'
import { cn } from '@/lib/utils'
import './activity-shimmer.css'

/** A light that runs over a text while something works on it. The text under it is muted. */
export function ActivityShimmerOverlay({
  children,
  className,
}: {
  children: ReactNode
  className?: string
}) {
  return (
    <span
      aria-hidden
      className="live-activity-focus pointer-events-none absolute inset-y-0 select-none"
    >
      <span className="live-activity-focus-counter block">
        <span
          className={cn(
            'live-activity-focus-aligned block text-foreground',
            className,
          )}
        >
          {children}
        </span>
      </span>
    </span>
  )
}
