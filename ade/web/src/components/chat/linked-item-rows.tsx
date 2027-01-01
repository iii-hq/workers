/**
 * The Context panel's rows for what a chat is linked to, beside the GitHub
 * pull requests it already lists: issues, tickets, and pull requests of other
 * services.
 */
import {
  Ban,
  CircleCheck,
  CircleDot,
  GitPullRequest,
  Plus,
  Unlink,
} from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import {
  foreignHost,
  isDropped,
  isPullRequest,
  type LinkedItem,
  type LinkedItemCategory,
  STATE_LABEL,
} from '@/lib/linked-items'
import {
  copyLinkEntry,
  ItemMenu,
  type ItemMenuEntry,
  menuIcons,
} from './context-items-rows'
import { LinkItemDialog, type ReadPullRequest } from './LinkItemDialog'

const PROVIDER_NAMES: Record<string, string> = {
  github: 'GitHub',
  gitlab: 'GitLab',
  bitbucket: 'Bitbucket',
  forgejo: 'Forgejo',
  gitea: 'Gitea',
  jira: 'Jira',
  linear: 'Linear',
}

/** The service as people write it; a worker's own name as it is. */
export function providerName(provider: string): string {
  return PROVIDER_NAMES[provider] ?? provider
}

/** Where an item is: its service, or the host one only claims to be GitHub's. */
const placeName = (item: LinkedItem) =>
  foreignHost(item) ?? providerName(item.provider)

const STATE_COLOR: Record<LinkedItemCategory, string | undefined> = {
  open: 'green',
  draft: undefined,
  merged: 'purple',
  closed: 'rose',
}

/** A closed issue is finished work, and wears what a merged request does. */
function look(item: LinkedItem) {
  const category = item.state?.category
  const color = category && STATE_COLOR[category]
  if (isPullRequest(item))
    return { icon: <GitPullRequest aria-hidden />, color }
  if (isDropped(item)) return { icon: <Ban aria-hidden /> }
  if (category === 'closed' || category === 'merged') {
    return { icon: <CircleCheck aria-hidden />, color: STATE_COLOR.merged }
  }
  return { icon: <CircleDot aria-hidden />, color }
}

/**
 * What a linked item's row shows, for the panel's own `Row`. `named` is the
 * title the conversation has for it, until its worker says one.
 */
export function linkedItemRow(item: LinkedItem, named?: string) {
  const state = item.state
    ? (item.state.name ?? STATE_LABEL[item.state.category])
    : null
  const title = item.title ?? named ?? item.scope
  return {
    ...look(item),
    label: (
      <>
        <span className="mr-1.5 font-mono text-xs text-ink-faint">
          {item.label}
        </span>
        {title}
      </>
    ),
    title: item.url ?? item.label,
    ariaLabel: [`${item.label} ${title}`.trim(), state]
      .filter(Boolean)
      .join(', '),
    description: (
      <span className="truncate">
        {[placeName(item), title !== item.scope ? item.scope : null]
          .filter(Boolean)
          .join(' · ')}
      </span>
    ),
    meta: state ? (
      <span className="rounded-sm bg-surface px-1.5 text-meta leading-4 text-ink-faint">
        {state}
      </span>
    ) : null,
  }
}

/** Open, copy the address, what the caller adds, unlink. */
export function LinkedItemMenu({
  item,
  entries: more = [],
  onOpen,
  onUnlink,
}: {
  item: LinkedItem
  /** Such as "Show in conversation". */
  entries?: ItemMenuEntry[]
  onOpen?: () => void
  onUnlink?: () => void
}) {
  const entries: ItemMenuEntry[] = []
  if (onOpen) {
    entries.push({
      label: `Open in ${placeName(item)}`,
      icon: menuIcons.open,
      onSelect: onOpen,
    })
  }
  if (item.url) entries.push(copyLinkEntry(item.url))
  entries.push(...more)
  if (onUnlink) {
    entries.push({
      label: 'Unlink',
      icon: <Unlink aria-hidden className="size-4 text-ink-faint" />,
      onSelect: onUnlink,
    })
  }
  return <ItemMenu label={`Actions for ${item.label}`} entries={entries} />
}

/** "+ Link" in the section's header, with its dialog. */
export function LinkItemButton({
  sessionId,
  repo,
  readPullRequest,
}: {
  sessionId: string
  repo: string | null
  readPullRequest?: ReadPullRequest
}) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button
        variant="quiet"
        size="sm"
        aria-label="Link a pull request or issue"
        onClick={() => setOpen(true)}
      >
        <Plus aria-hidden className="size-4" />
        Link
      </Button>
      {open ? (
        <LinkItemDialog
          sessionId={sessionId}
          repo={repo}
          readPullRequest={readPullRequest}
          onClose={() => setOpen(false)}
        />
      ) : null}
    </>
  )
}
