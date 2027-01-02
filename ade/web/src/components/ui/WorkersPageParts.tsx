/**
 * The Workers page's frame: its shell, header, sidebar and main column, and
 * inside a worker the tabs, badges and buttons. They are the shared parts in
 * the page's one look (`pages/Workers/workers.css`), so the page says what is
 * there and never how it looks. Cards: `WorkersCardParts`; form controls:
 * `WorkersFieldParts`.
 */

import type { ComponentProps } from 'react'
import { Badge } from '@/components/shadcn/badge'
import { Button } from '@/components/shadcn/button'
import { DropdownMenuContent } from '@/components/shadcn/dropdown-menu'
import { Tabs, TabsContent, TabsList } from '@/components/shadcn/tabs'
import { cn } from '@/lib/utils'
import { PageHeader, PageMain, PageShell, PageSidebar } from './PageChrome'
import { Skeleton } from './Skeleton'
import { StatusBar, Toolbar } from './Toolbar'

export function WorkersShell(
  props: Omit<ComponentProps<typeof PageShell>, 'className'>,
) {
  return <PageShell {...props} className="wk-surface font-inter" />
}

export function WorkersHeader(
  props: Omit<ComponentProps<typeof PageHeader>, 'className'>,
) {
  return <PageHeader {...props} className="wk-header" />
}

export function WorkersSidebarFrame(
  props: Omit<ComponentProps<typeof PageSidebar>, 'className'>,
) {
  return <PageSidebar {...props} className="wk-sidebar" />
}

export function WorkersMain(
  props: Omit<ComponentProps<typeof PageMain>, 'className'>,
) {
  return <PageMain {...props} className="wk-main" />
}

/** The header's one action. In a narrow pane it folds to its icon. */
export function WorkersAddButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-add-worker" />
}

/** From a worker back to the list, where only one of them fits. */
export function WorkersBackButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-back" />
}

const SKELETON = {
  block: 'wk-skeleton-block',
  title: 'wk-skeleton-title',
  field: 'wk-skeleton-field',
  apply: 'wk-loading-apply',
  'section-title': 'wk-loading-title',
  'section-description': 'wk-loading-description',
  'section-field': 'wk-loading-field',
} as const

/** A placeholder the size of what it stands for. */
export function WorkersSkeleton({
  shape,
  ...props
}: Omit<ComponentProps<typeof Skeleton>, 'className'> & {
  shape: keyof typeof SKELETON
}) {
  return <Skeleton {...props} className={SKELETON[shape]} />
}

/** Another worker, by its status dot and its name. */
export function WorkerPillButton(
  props: Omit<ComponentProps<typeof Button>, 'className' | 'variant' | 'size'>,
) {
  return <Button {...props} variant="muted" size="sm" className="gap-2" />
}

/** A worker's state, tinted with its colour. */
export function WorkerStateBadge({
  tone,
  ...props
}: Omit<ComponentProps<typeof Badge>, 'className' | 'variant'> & {
  tone: string
}) {
  return (
    <Badge
      {...props}
      variant={tone === 'alert' ? 'destructive' : 'secondary'}
      className={cn('wk-badge font-inter', `wk-badge-${tone}`)}
    />
  )
}

/** A version in the machine face. */
export function WorkerVersionBadge(
  props: Omit<ComponentProps<typeof Badge>, 'className'>,
) {
  return <Badge {...props} className="wk-machine" />
}

/** The newer version, beside a worker's state. */
export function WorkerUpdateBadge(
  props: Omit<ComponentProps<typeof Badge>, 'className' | 'variant'>,
) {
  return (
    <Badge
      {...props}
      variant="outline"
      className="wk-machine border-border bg-muted text-ok"
    />
  )
}

export function WorkerMenu(
  props: Omit<ComponentProps<typeof DropdownMenuContent>, 'className'>,
) {
  return <DropdownMenuContent {...props} className="wk-menu" />
}

export function WorkerTabs(
  props: Omit<ComponentProps<typeof Tabs>, 'className'>,
) {
  return <Tabs {...props} className="wk-tabs" />
}

export function WorkerTabsList(
  props: Omit<ComponentProps<typeof TabsList>, 'className' | 'variant'>,
) {
  return <TabsList {...props} variant="line" className="wk-tablist" />
}

export function WorkerTabsContent(
  props: Omit<ComponentProps<typeof TabsContent>, 'className'>,
) {
  return <TabsContent {...props} className="wk-tab" />
}

/** Whether the log scrolls with its last line; pressed while it does. */
export function LogFollowButton(
  props: Omit<ComponentProps<typeof Button>, 'className'>,
) {
  return <Button {...props} className="wk-follow" />
}

/** The strip under the log: it wraps in a narrow pane. */
export function LogStatusBar(
  props: Omit<ComponentProps<typeof StatusBar>, 'className'>,
) {
  return <StatusBar {...props} className="h-auto min-h-7 flex-wrap py-1" />
}

/** The settings' bar with Save: it stays on top while the form scrolls. */
export function WorkerApplyBar(
  props: Omit<ComponentProps<typeof Toolbar>, 'className'>,
) {
  return <Toolbar {...props} className="wk-applybar" />
}
