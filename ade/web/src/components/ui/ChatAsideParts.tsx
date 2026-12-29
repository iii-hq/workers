import type { ComponentProps } from 'react'
import { Badge } from '@/components/shadcn/badge'
import { Button } from '@/components/shadcn/button'
import { Tabs, TabsList, TabsTrigger } from '@/components/shadcn/tabs'
import { BottomSheetContent } from './BottomSheet'
import { PageSidebar } from './PageChrome'

export function ChatAsideTabs(
  props: Omit<ComponentProps<typeof Tabs>, 'className'>,
) {
  return <Tabs {...props} className="min-w-0 flex-1 self-stretch font-inter" />
}

export function ChatAsideTabsList(
  props: Omit<ComponentProps<typeof TabsList>, 'className'>,
) {
  return (
    <TabsList
      {...props}
      className="w-full justify-start gap-1 p-0 group-data-horizontal/tabs:h-full"
    />
  )
}

export function SideChatLifetimeBadge(
  props: Omit<ComponentProps<typeof Badge>, 'className'>,
) {
  return (
    <Badge
      {...props}
      className="h-6 cursor-default gap-1.5 rounded-md px-1.5 text-xs text-foreground [&>svg]:size-4!"
    />
  )
}

export function SideChatOptionsSheet(
  props: Omit<ComponentProps<typeof BottomSheetContent>, 'className'>,
) {
  return (
    <BottomSheetContent {...props} className="mx-auto max-w-115 font-sans" />
  )
}

/** Full-height panel tab with the existing ink rule on its bottom edge. */
export function ChatAsideTab(
  props: Omit<ComponentProps<typeof TabsTrigger>, 'className'>,
) {
  return (
    <TabsTrigger
      {...props}
      className="h-full flex-none gap-1.5 rounded-none px-2 text-body font-medium text-muted-foreground hover:text-foreground data-active:text-foreground data-active:shadow-none group-data-horizontal/tabs:after:bottom-0 group-data-horizontal/tabs:after:h-0.5 dark:data-active:border-transparent dark:data-active:bg-transparent"
    />
  )
}

/** A hairline on the edge the panel shares with the chat. */
export function ChatAsidePanel({
  side,
  ...props
}: Omit<ComponentProps<typeof PageSidebar>, 'className'>) {
  return (
    <PageSidebar
      {...props}
      side={side}
      className={
        side === 'left' ? 'border-r border-edge' : 'border-l border-edge'
      }
    />
  )
}

export function SideChatDiscardButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="hover:text-destructive" />
}
