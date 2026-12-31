import type { ComponentProps } from 'react'
import {
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from '@/components/shadcn/dialog'
import { cn } from '@/lib/utils'
import { CollapsibleCard, CollapsibleCardTrigger } from './CollapsibleCard'
import { ObserverIcon } from './ObserverIcon'
import { Tabs, TabsContent } from './Tabs'

// viewport: phone chrome — the sm utility here is the console's
// phone-vs-desktop presentation (touch sizes), not pane layout;
// see viewport-breakpoint-conformance.test.ts.

export function ObserverDialogContent(
  props: Omit<ComponentProps<typeof DialogContent>, 'className'>,
) {
  return (
    <DialogContent
      {...props}
      className="max-h-[min(40rem,calc(100dvh-2rem))] gap-0 overflow-y-auto p-0"
    />
  )
}

export function ObserverDialogTitle(
  props: Omit<ComponentProps<typeof DialogTitle>, 'className'>,
) {
  return <DialogTitle {...props} className="text-base font-semibold text-ink" />
}

export function ObserverDialogDescription(
  props: Omit<ComponentProps<typeof DialogDescription>, 'className'>,
) {
  return (
    <DialogDescription
      {...props}
      className="mt-1.5 text-sm text-pretty text-ink-faint"
    />
  )
}

export function ObserverDialogFooter(
  props: Omit<ComponentProps<typeof DialogFooter>, 'className'>,
) {
  return (
    <DialogFooter
      {...props}
      className="m-0 rounded-b-xl border-dialog-edge bg-transparent px-5 py-3"
    />
  )
}

const OBSERVER_FILL = {
  warn: 'fill-warn',
  faint: 'fill-ink-faint',
  ghost: 'fill-ink-ghost',
} as const

export function ObserverStateIcon({
  tone = 'warn',
  className,
  ...props
}: ComponentProps<typeof ObserverIcon> & {
  tone?: keyof typeof OBSERVER_FILL
}) {
  return (
    <ObserverIcon {...props} className={cn(OBSERVER_FILL[tone], className)} />
  )
}

export function ObserverActivitySurface({
  fired,
  open,
  ...props
}: Omit<ComponentProps<typeof CollapsibleCard>, 'className'> & {
  fired: boolean
}) {
  return (
    <CollapsibleCard
      {...props}
      open={open}
      className={cn(
        '@container',
        fired && 'observer-activity-collapsible',
        fired && !open && 'observer-activity-collapsible--compact',
      )}
    />
  )
}

export function ObserverActivityTrigger({
  fired,
  ...props
}: Omit<ComponentProps<typeof CollapsibleCardTrigger>, 'className'> & {
  fired: boolean
}) {
  return (
    <CollapsibleCardTrigger
      {...props}
      className={
        fired
          ? 'group observer-activity-collapsible__trigger select-none'
          : 'p-4 select-none sm:p-3'
      }
    />
  )
}

/** The activity's two views, under a line of their own. */
export function ObserverActivityTabs(
  props: Omit<ComponentProps<typeof Tabs>, 'className'>,
) {
  return <Tabs {...props} className="border-t border-edge" />
}

export function ObserverActivityTabsContent(
  props: Omit<ComponentProps<typeof TabsContent>, 'className'>,
) {
  return <TabsContent {...props} className="p-4 sm:p-3" />
}
