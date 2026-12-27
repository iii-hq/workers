/**
 * From T3 Code (apps/web/src/components/sidebar/SidebarThreadRow.tsx at
 * 72387102edd: `itemNode` and the items it draws).
 * Copyright (c) 2026 T3 Tools Inc., MIT: see ade/NOTICE.
 *
 * Changed for iii: one component per item instead of a function inside the row,
 * the console's icons and tokens. Terminals and the badges for linked pull
 * requests and issues come in ready-made. No branch.
 */
import { Bot, Monitor } from '@iii-workers/icons'
import { type CSSProperties, Fragment, type ReactNode } from 'react'
import { ProjectDot } from '@/components/projects/ProjectDot'
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from '@/components/shadcn/tooltip'
import { BUILT_IN_HARNESS } from '@/lib/harnesses'
import type { SidebarRowToken } from '@/lib/sidebar-row-layout'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import { currentProvider, SidebarProviderStack } from './SidebarProviderStack'
import {
  namesHarness,
  namesModel,
  type SidebarRowContent,
  sidebarRowItemFlexClassName,
} from './sidebarRowLines'
import type { SidebarThreadRowProps } from './types'

const TEXT_CLASS_NAME = 'text-xs text-ink-faint'

/** An icon that stands for a name. Its tooltip says it, or more (`tip`). */
export function CompactIcon({
  label,
  tip = label,
  className,
  children,
}: {
  label: string
  tip?: string
  className?: string
  children: ReactNode
}) {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <span
            role="img"
            aria-label={label}
            className={cn(
              'inline-flex shrink-0 items-center gap-1',
              TEXT_CLASS_NAME,
              className,
            )}
          />
        }
      >
        {children}
      </TooltipTrigger>
      <TooltipContent side="top">{tip}</TooltipContent>
    </Tooltip>
  )
}

interface SidebarRowItemsProps {
  tokens: ReadonlyArray<SidebarRowToken>
  content: SidebarRowContent
  row: SidebarThreadRowProps
  titleStretches: boolean
  title: ReactNode
  /** The time, where the layout puts it inside a line; none beside a status. */
  time: ReactNode
}

function SidebarRowItem({
  token,
  row,
  titleStretches,
  title,
  time,
}: Omit<SidebarRowItemsProps, 'tokens' | 'content'> & {
  token: SidebarRowToken
}): ReactNode {
  const { thread } = row
  const flex = sidebarRowItemFlexClassName(token, titleStretches)
  switch (token.id) {
    case 'title':
      return title
    case 'time':
      return !time ? null : (
        <span
          className={cn(
            'min-w-0 shrink-[0.01] truncate tabular-nums',
            TEXT_CLASS_NAME,
          )}
        >
          {time}
        </span>
      )
    case 'projectIcon':
      return <ProjectDot color={row.project?.color} />
    case 'projectName':
      return (
        <span
          className={cn('truncate font-normal', TEXT_CLASS_NAME, flex)}
          dir={textDirection(row.project?.name ?? '')}
        >
          {row.project?.name}
        </span>
      )
    case 'environment': {
      const label = row.environmentLabel ?? ''
      const icon = <Monitor aria-hidden className="size-4 shrink-0" />
      return token.form === 'compact' ? (
        <CompactIcon label={label}>{icon}</CompactIcon>
      ) : (
        <span
          className={cn('flex items-center gap-1.5', TEXT_CLASS_NAME, flex)}
        >
          {icon}
          <span className="min-w-0 truncate" dir={textDirection(label)}>
            {label}
          </span>
        </span>
      )
    }
    case 'terminals':
      return row.terminals
    case 'pullRequest':
      return row.pullRequestBadge
    case 'issues':
      return row.issueBadge
    case 'subagents': {
      const count = thread.runningSubagentCount
      return (
        <CompactIcon
          label={
            count === 1 ? '1 sub-agent running' : `${count} sub-agents running`
          }
        >
          <Bot aria-hidden className="size-4 shrink-0" />
          {count}
        </CompactIcon>
      )
    }
    case 'agents':
      if (namesModel(token))
        return (
          // The row's description says it, once.
          <span
            aria-hidden
            data-model-name=""
            className={cn('truncate font-normal', TEXT_CLASS_NAME, flex)}
          >
            {row.modelLabel ??
              currentProvider(thread, row.providerEntryByInstanceId)?.name ??
              BUILT_IN_HARNESS.name}
          </span>
        )
      return namesHarness(token) ? (
        // The row's description says it, once.
        <span
          aria-hidden
          data-harness-name=""
          className={cn('truncate font-normal', TEXT_CLASS_NAME, flex)}
        >
          {currentProvider(thread, row.providerEntryByInstanceId)?.name}
        </span>
      ) : (
        <span aria-hidden className="pointer-events-none inline-flex shrink-0">
          <SidebarProviderStack
            thread={thread}
            providerEntryByInstanceId={row.providerEntryByInstanceId}
          />
        </span>
      )
    case 'spacer':
      return (
        <span
          className={cn(
            flex,
            // An empty spacer still adds a gap, which would cut a truncated title short.
            '-ml-1.5',
          )}
        />
      )
  }
}

/** A clipped line keeps room past its right edge without moving its items: for
 *  the focus ring of a badge that ends it, and for a finger. */
export const LINE_END_ROOM = '-mr-0.75 pr-0.75'

/** The items of one line, without those this thread has nothing for. */
export function SidebarRowItems({
  tokens,
  content,
  ...item
}: SidebarRowItemsProps) {
  const draw = (some: readonly SidebarRowToken[]) =>
    some.map((token) => (
      <Fragment key={token.key}>
        <SidebarRowItem token={token} {...item} />
      </Fragment>
    ))
  const shown = tokens.filter((token) =>
    token.id === 'time'
      ? item.time !== null
      : content.has(token.id) || namesModel(token),
  )
  const title = shown.findIndex(({ id }) => id === 'title')
  if (title < 1) return draw(shown)
  // Icons and badges don't shrink. What stands before the title is cut as one,
  // or on a crowded line it would push the title out of sight.
  const before = shown.slice(0, title)
  return (
    <>
      <div
        className={cn(
          'flex h-5 min-w-0 grow-(--spacers) items-center gap-1.5 overflow-x-clip',
          LINE_END_ROOM,
        )}
        style={
          {
            '--spacers': before.filter(({ id }) => id === 'spacer').length,
          } as CSSProperties
        }
      >
        {draw(before)}
      </div>
      {draw(shown.slice(title))}
    </>
  )
}
