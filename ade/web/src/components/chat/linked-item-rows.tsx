/**
 * The Context panel's rows for what a chat is linked to, beside the GitHub
 * pull requests it already lists: issues, tickets, and pull requests of other
 * services.
 */
import { Plus, Unlink } from '@iii-workers/icons'
import { useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { itemChecks } from '@/lib/known-checks'
import {
  foreignHost,
  type LinkedItem,
  linkedItemState,
} from '@/lib/linked-items'
import { ChecksMark, checksWords } from './ChecksMark'
import {
  copyLinkEntry,
  ItemMenu,
  type ItemMenuEntry,
  menuIcons,
} from './context-items-rows'
import { LinkItemDialog, type ReadPullRequest } from './LinkItemDialog'
import { linkedItemLook } from './linked-item-look'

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

/**
 * What a linked item's row shows, for the panel's own `Row`. `named` is the
 * title the conversation has for it, until its worker says one. Its list calls
 * `useChecksOfEach`, so that the checks are those of now.
 */
export function linkedItemRow(item: LinkedItem, named?: string) {
  const state = linkedItemState(item)
  const { Icon, color } = linkedItemLook(item)
  const title = item.title ?? named ?? item.scope
  const checks = itemChecks([item])
  const words = checks && checksWords(checks)
  return {
    icon: <Icon aria-hidden />,
    color,
    label: (
      <>
        <span className="mr-1.5 font-mono text-xs text-ink-faint">
          {item.label}
        </span>
        {title}
      </>
    ),
    title: item.url ?? item.label,
    ariaLabel: [`${item.label} ${title}`.trim(), state, words]
      .filter(Boolean)
      .join(', '),
    description: (
      <span className="truncate">
        {[placeName(item), title !== item.scope ? item.scope : null]
          .filter(Boolean)
          .join(' · ')}
      </span>
    ),
    meta:
      state || checks ? (
        <>
          {checks ? (
            <span title={words ?? undefined} className="mr-1.5 text-meta">
              <ChecksMark
                counts={checks.counts}
                runningNow={checks.runningNow}
              />
            </span>
          ) : null}
          {state ? (
            <span className="rounded-sm bg-surface px-1.5 text-meta leading-4 text-ink-faint">
              {state}
            </span>
          ) : null}
        </>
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
