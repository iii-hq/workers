/*
 * The lists behind a chat's linked-item badges, and how each state looks.
 * From T3 Code's ThreadStatusIndicators.tsx (MIT, ade/NOTICE).
 * Copyright (c) 2026 T3 Tools Inc.
 */
import {
  Ban,
  CircleCheck,
  CircleDot,
  GitMerge,
  GitPullRequest,
  GitPullRequestClosed,
  GitPullRequestDraft,
  type IconComponent,
  Layers,
  SquareKanban,
} from '@iii-workers/icons'
import { useLayoutEffect, useRef, useState } from 'react'
import { ChecksMark, checksWords } from '@/components/chat/ChecksMark'
import { providerName } from '@/components/chat/linked-item-rows'
import { ProviderIcon } from '@/components/chat/ProviderIcon'
import { Button } from '@/components/shadcn/button'
import { useChecks } from '@/hooks/use-checks'
import {
  foreignHost,
  type LinkedItem,
  type LinkedItemCategory,
} from '@/lib/linked-items'
import { textDirection } from '@/lib/text-direction'
import { cn } from '@/lib/utils'
import {
  type IssueState,
  issueState,
  LINKED_ITEMS_PREVIEW_LIMIT,
  type PullRequestChain,
  previewChains,
  pullRequestsWord,
  stateLabel,
} from './linked-item-badge'

const TONE: Record<LinkedItemCategory, string> = {
  open: 'text-ok-strong',
  draft: 'text-ink-faint',
  merged: 'text-merged',
  closed: 'text-alert-strong',
}

const PULL_REQUEST_ICON: Record<LinkedItemCategory, IconComponent> = {
  open: GitPullRequest,
  draft: GitPullRequestDraft,
  merged: GitMerge,
  closed: GitPullRequestClosed,
}

export interface Look {
  Icon: IconComponent
  tone: string
}

export function pullRequestLook(state: LinkedItemCategory | undefined): Look {
  return state
    ? { Icon: PULL_REQUEST_ICON[state], tone: TONE[state] }
    : { Icon: GitPullRequest, tone: 'text-ink-faint' }
}

/**
 * A closed issue is finished work: it wears what a merged pull request does.
 * One that was dropped must not look like it.
 */
export function issueLook(state: IssueState | undefined): Look {
  if (state === 'dropped') return { Icon: Ban, tone: 'text-ink-faint' }
  if (state === 'closed' || state === 'merged')
    return { Icon: CircleCheck, tone: TONE.merged }
  return { Icon: CircleDot, tone: state ? TONE[state] : 'text-ink-faint' }
}

/** The service's logo, where iii has one, beside its name. */
function TrackerMark({ provider }: { provider: string }) {
  if (provider === 'github')
    return <ProviderIcon providerId="github" label="GitHub" />
  if (provider === 'kanban')
    return <SquareKanban aria-hidden className="size-4 shrink-0" />
  return null
}

function LinkedItemRow({
  item,
  look: { Icon, tone },
  withPlace = false,
  links = true,
}: {
  item: LinkedItem
  look: Look
  /** The hover card only names them: the pointer never gets to it. */
  links?: boolean
  /** Says under the title which service it is on, and where there. */
  withPlace?: boolean
}) {
  const state = stateLabel(item)
  const checks = useChecks([item])
  const host = foreignHost(item)
  const title = item.title ?? item.scope
  // The Context panel's words for the same (`linkedItemRow`).
  const place = [
    host ?? providerName(item.provider),
    item.title && item.scope !== item.title ? item.scope : null,
  ]
    .filter(Boolean)
    .join(' · ')
  const content = (
    <>
      <Icon
        role={state ? 'img' : undefined}
        aria-hidden={state ? undefined : true}
        aria-label={state}
        className={cn('size-4 shrink-0', tone)}
      />
      <span className="min-w-0 flex-1">
        <span className="flex min-w-0 items-center gap-2">
          <span className="max-w-32 shrink-0 truncate font-mono tabular-nums">
            {item.label}
          </span>
          <span
            dir={textDirection(title)}
            className="min-w-0 truncate text-ink-faint"
          >
            {title}
          </span>
        </span>
        {withPlace && place ? (
          <span className="flex min-w-0 items-center gap-1 text-meta text-ink-faint">
            {host ? null : <TrackerMark provider={item.provider} />}
            <span className="min-w-0 truncate">{place}</span>
          </span>
        ) : null}
      </span>
      {checks ? (
        <span className="inline-flex shrink-0 items-center gap-1 text-meta text-ink-faint">
          <ChecksMark counts={checks.counts} runningNow={checks.runningNow} />
          {checks.last ? <span aria-hidden>last known</span> : null}
          <span className="sr-only">{checksWords(checks)}</span>
        </span>
      ) : null}
    </>
  )
  const className = cn(
    'flex min-w-0 items-center gap-2',
    links && 'rounded-sm px-1 py-1 pointer-coarse:min-h-11',
  )
  return (
    <li
      data-linked-item={item.id}
      tabIndex={links && !item.url ? -1 : undefined}
    >
      {links && item.url ? (
        <a
          href={item.url}
          target="_blank"
          rel="noopener noreferrer"
          className={cn(
            className,
            'outline-none hover:bg-surface-hover focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset',
          )}
        >
          {content}
        </a>
      ) : (
        <div className={className}>{content}</div>
      )}
    </li>
  )
}

function useListExpansion() {
  const list = useRef<HTMLUListElement>(null)
  const [expanded, setExpanded] = useState(false)
  useLayoutEffect(() => {
    if (!expanded) return
    // A preview can end halfway through a stack. Count items, not headings.
    const items =
      list.current?.querySelectorAll<HTMLElement>('[data-linked-item]')
    const first = items?.[LINKED_ITEMS_PREVIEW_LIMIT]
    if (!first) return
    const target = first.querySelector('a') ?? first
    target.focus()
  }, [expanded])
  return { list, expanded, expand: () => setExpanded(true) }
}

function Overflow({ hidden, expand }: { hidden: number; expand?: () => void }) {
  if (hidden <= 0) return null
  return expand ? (
    <Button
      data-linked-items-hidden=""
      variant="quiet"
      size="touch"
      className="w-full"
      onClick={expand}
    >
      +{hidden} more
    </Button>
  ) : (
    <div data-linked-items-hidden="" className="px-1 pt-1 text-ink-faint">
      +{hidden} more
    </div>
  )
}

/** "Stack 3 pull requests", or "Stack 2 of 3 …" when not all are linked. */
function StackHeading({
  chain,
  className,
}: {
  chain: PullRequestChain
  className?: string
}) {
  return (
    <div
      className={cn(
        'flex min-w-0 items-center gap-2 text-ink-faint',
        className,
      )}
    >
      <Layers aria-hidden className="size-4 shrink-0" />
      <span className="shrink-0 text-ink">Stack</span>
      <span className="min-w-0 truncate">
        {chain.linked < chain.stackSize ? `${chain.linked} of ` : ''}
        {chain.stackSize} {pullRequestsWord(chain.items[0], chain.stackSize)}
      </span>
    </div>
  )
}

export function PullRequestList({
  chains,
  links = true,
}: {
  chains: readonly PullRequestChain[]
  links?: boolean
}) {
  const { list, expanded, expand } = useListExpansion()
  const { shown, hidden } =
    links && expanded ? { shown: chains, hidden: 0 } : previewChains(chains)
  const row = (item: LinkedItem) => (
    <LinkedItemRow
      key={item.id}
      item={item}
      look={pullRequestLook(item.state?.category)}
      // On GitHub the number says enough, as in the Context panel.
      withPlace={item.provider !== 'github' || foreignHost(item) !== undefined}
      links={links}
    />
  )
  // Links have a padding of their own, which the stack's heading lines up with.
  const gap = links ? 'gap-1' : 'gap-1.5'
  return (
    <>
      <ul ref={list} className={cn('flex flex-col', gap)}>
        {shown.map((chain) =>
          chain.stackSize === 0 ? (
            chain.items.map(row)
          ) : (
            <li
              key={chain.key}
              data-linked-stack=""
              className={cn(
                'rounded-md outline outline-border',
                links ? 'py-0.5' : '-mx-1.5 px-1.5 py-1',
              )}
            >
              <StackHeading
                chain={chain}
                className={links ? 'px-1' : undefined}
              />
              <ul
                className={cn('flex flex-col', links ? 'mt-1' : 'mt-1.5', gap)}
              >
                {chain.items.map(row)}
              </ul>
            </li>
          ),
        )}
      </ul>
      <Overflow hidden={hidden} expand={links ? expand : undefined} />
    </>
  )
}

export function IssueList({ issues }: { issues: readonly LinkedItem[] }) {
  const { list, expanded, expand } = useListExpansion()
  const shown = expanded ? issues : issues.slice(0, LINKED_ITEMS_PREVIEW_LIMIT)
  return (
    <>
      <ul ref={list} className="flex flex-col gap-1">
        {shown.map((item) => (
          <LinkedItemRow
            key={item.id}
            item={item}
            look={issueLook(issueState(item))}
            withPlace
          />
        ))}
      </ul>
      <Overflow hidden={issues.length - shown.length} expand={expand} />
    </>
  )
}
