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
  Unlink,
} from '@iii-workers/icons'
import { useState } from 'react'
import {
  foreignHost,
  isDropped,
  isPullRequest,
  type LinkedItem,
  STATE_LABEL,
} from '@/lib/linked-items'
import {
  copyLinkEntry,
  ItemMenu,
  type ItemMenuEntry,
  menuIcons,
  SectionButton,
  StatePill,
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

/** A closed issue is finished work, unless it was dropped. */
function itemIcon(item: LinkedItem) {
  const category = item.state?.category
  if (isPullRequest(item)) return <GitPullRequest aria-hidden />
  if (isDropped(item)) return <Ban aria-hidden />
  if (category === 'closed' || category === 'merged')
    return <CircleCheck aria-hidden />
  return <CircleDot aria-hidden />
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
    icon: itemIcon(item),
    label: (
      <>
        <span className="mr-1.5 font-mono text-body text-ink-faint">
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
    meta: state ? <StatePill>{state}</StatePill> : null,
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
      icon: <Unlink aria-hidden className="text-ink-faint" />,
      onSelect: onUnlink,
    })
  }
  return (
    <ItemMenu
      label={`Actions for ${item.label}`}
      title={item.title ?? item.label}
      detail={[item.title ? item.label : null, placeName(item)]
        .filter(Boolean)
        .join(' · ')}
      entries={entries}
    />
  )
}

/** "+ Link" in the section's header, with its dialog. */
export function LinkItemButton({
  phone,
  sessionId,
  repo,
  readPullRequest,
}: {
  phone: boolean
  sessionId: string
  repo: string | null
  readPullRequest?: ReadPullRequest
}) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <SectionButton
        phone={phone}
        aria-label="Link a pull request or issue"
        onClick={() => setOpen(true)}
      >
        Link
      </SectionButton>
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
