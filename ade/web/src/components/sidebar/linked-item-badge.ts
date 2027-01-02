/*
 * What the badges for a chat's linked items say. From T3 Code's
 * threadPullRequests.ts and ThreadStatusIndicators.tsx (MIT, ade/NOTICE).
 * Copyright (c) 2026 T3 Tools Inc.
 */
import {
  foreignHost,
  isDropped,
  type LinkedItem,
  type LinkedItemCategory,
  STATE_LABEL,
} from '@/lib/linked-items'

/* Hover previews stay short: hundreds of rows would fill the screen and
   freeze the page. */
export const LINKED_ITEMS_PREVIEW_LIMIT = 8

/** The service's own word for the state, else ours; nothing when unknown. */
export function stateLabel(item: LinkedItem): string | undefined {
  return item.state && (item.state.name ?? STATE_LABEL[item.state.category])
}

const TITLE_LIMIT = 200
const characters = new Intl.Segmenter(undefined, { granularity: 'grapheme' })

/** A title as far as anyone listens to it, cut between whole characters. */
export function spokenTitle(title: string): string {
  if (title.length <= TITLE_LIMIT) return title
  let end = 0
  // A little past the limit, so the character on it is seen whole.
  const near = title.slice(0, TITLE_LIMIT + 50)
  for (const { index, segment } of characters.segment(near)) {
    if (index + segment.length > TITLE_LIMIT) break
    end = index + segment.length
  }
  return `${title.slice(0, end).trimEnd()}…`
}

/** One pull request, or the linked ones of a stack, lowest first. */
export interface PullRequestChain {
  key: string
  items: LinkedItem[]
  /** How many pull requests the stack has, linked or not; 0 when it is none. */
  stackSize: number
  /** How many of them are linked, also where `items` is cut for a preview. */
  linked: number
}

/** Work to come back to. One whose state nobody read yet may be. */
const isOpen = (item: LinkedItem) =>
  item.state === undefined ||
  item.state.category === 'open' ||
  item.state.category === 'draft'

/** Pull requests by stack: those with open work first, then the last linked. */
export function pullRequestChains(
  pullRequests: readonly LinkedItem[],
): PullRequestChain[] {
  const chains = new Map<string, PullRequestChain>()
  for (const item of [...pullRequests].reverse()) {
    const key = item.stack
      ? `${item.host}/${item.scope} stack ${item.stack.id}`
      : item.id
    const chain = chains.get(key) ?? { key, items: [], stackSize: 0, linked: 0 }
    chain.items.push(item)
    chain.linked += 1
    chains.set(key, chain)
  }
  const all = [...chains.values()].map((chain): PullRequestChain => {
    if (chain.items.length < 2) return chain
    const position = (item: LinkedItem) => item.stack?.position ?? Infinity
    const items = chain.items
      .reverse()
      .sort((a, b) =>
        position(a) === position(b) ? 0 : position(a) - position(b),
      )
    return {
      ...chain,
      items,
      // Not spread into one call: a long enough list would overflow it.
      stackSize: items.reduce(
        (size, item) => Math.max(size, item.stack?.size ?? 0),
        items.length,
      ),
    }
  })
  return [
    ...all.filter((chain) => chain.items.some(isOpen)),
    ...all.filter((chain) => !chain.items.some(isOpen)),
  ]
}

/** The chains a preview shows, cut after `LINKED_ITEMS_PREVIEW_LIMIT` rows. */
export function previewChains(chains: readonly PullRequestChain[]): {
  shown: PullRequestChain[]
  hidden: number
} {
  const shown: PullRequestChain[] = []
  let room = LINKED_ITEMS_PREVIEW_LIMIT
  let hidden = 0
  for (const chain of chains) {
    const items = chain.items.slice(0, room)
    if (items.length > 0) shown.push({ ...chain, items })
    room -= items.length
    hidden += chain.items.length - items.length
  }
  return { shown, hidden }
}

/**
 * Open while one is, and nothing while one is unknown; then draft when all are,
 * open when only some of them are, merged when all are, else closed.
 */
export function overallState(
  pullRequests: readonly LinkedItem[],
): LinkedItemCategory | undefined {
  const states = pullRequests.map((item) => item.state?.category)
  const all = (category: LinkedItemCategory) =>
    states.every((state) => state === category)
  if (states.includes('open')) return 'open'
  if (states.includes(undefined)) return undefined
  if (all('draft')) return 'draft'
  if (states.includes('draft')) return 'open'
  return all('merged') ? 'merged' : 'closed'
}

/** An issue's state; `dropped` is one closed without the work being done. */
export type IssueState = LinkedItemCategory | 'dropped'

export function issueState(item: LinkedItem): IssueState | undefined {
  return isDropped(item) ? 'dropped' : item.state?.category
}

/**
 * Open while one is, and nothing while one is unknown; then draft while one
 * is, dropped while one is, else closed.
 */
export function overallIssueState(
  issues: readonly LinkedItem[],
): IssueState | undefined {
  const states = issues.map(issueState)
  if (states.includes('open')) return 'open'
  if (states.includes(undefined)) return undefined
  if (states.includes('draft')) return 'draft'
  return states.includes('dropped') ? 'dropped' : 'closed'
}

const isMergeRequest = (item: LinkedItem) => item.provider === 'gitlab'

/** "pull requests", in the words of the service the item is on. */
export function pullRequestsWord(item: LinkedItem, count: number): string {
  const word = isMergeRequest(item) ? 'merge request' : 'pull request'
  return count === 1 ? word : `${word}s`
}

/** The item's label, and its host where that is a surprise. */
function namedItem(item: LinkedItem): string {
  const host = foreignHost(item)
  return host ? `${item.label} on ${host}` : item.label
}

/** "PR #482, open: Fix the totals". */
export function pullRequestLabel(item: LinkedItem): string {
  const state = stateLabel(item)?.toLowerCase() ?? 'state unknown'
  const lead = `${isMergeRequest(item) ? 'MR' : 'PR'} ${namedItem(item)}, ${state}`
  return item.title ? `${lead}: ${spokenTitle(item.title)}` : lead
}

export interface LinkBadge<State = LinkedItemCategory> {
  /** What the badge writes beside its icon. */
  text: string
  /** Its name for screen readers. */
  label: string
  /** The state its colour shows; absent when it is unknown. */
  state?: State
  /** A stack wears a symbol of its own. */
  stack: boolean
  /** The one item it stands for; absent when it stands for several. */
  item?: LinkedItem
}

/** The badge for a chat's pull requests, whose chains are `chains`. */
export function pullRequestBadge(
  pullRequests: readonly LinkedItem[],
  chains: readonly PullRequestChain[],
): LinkBadge | null {
  const first = chains[0]?.items
  // The top open layer: the work the chat is on. Without one, the top.
  const lead = first?.filter(isOpen).at(-1) ?? first?.at(-1)
  if (!lead) return null
  if (pullRequests.length === 1) {
    return {
      text: lead.key,
      label: pullRequestLabel(lead),
      state: lead.state?.category,
      stack: false,
      item: lead,
    }
  }
  const state = overallState(pullRequests)
  const count = pullRequests.length
  if (chains.length === 1) {
    const size = chains[0].stackSize
    return {
      // The linked ones, whose state the badge shows; the label has the rest.
      text: String(count),
      label: [
        `Stack of ${size} ${pullRequestsWord(lead, size)}`,
        count < size ? `${count} linked` : null,
        state,
      ]
        .filter(Boolean)
        .join(', '),
      state,
      stack: true,
    }
  }
  const more = `${pullRequestLabel(lead)}, and ${count - 1} more linked`
  return {
    text: `+${count}`,
    label: state ? `${more}; overall ${state}` : more,
    state,
    stack: false,
  }
}

/** The badge for a chat's issues, tickets and whatever else is linked. */
export function issueBadge(
  issues: readonly LinkedItem[],
): LinkBadge<IssueState> | null {
  const first = issues[0]
  if (!first) return null
  if (issues.length === 1) {
    const name = first.kind === 'issue' ? 'Issue ' : ''
    const title = first.title ? `: ${spokenTitle(first.title)}` : ''
    const state = stateLabel(first)
    return {
      text: first.label.replace(/^#/, ''),
      label: `${name}${namedItem(first)}${title}${state ? `, ${state.toLowerCase()}` : ''}`,
      state: issueState(first),
      stack: false,
      item: first,
    }
  }
  const word = issues.every((item) => item.kind === 'issue')
    ? 'issues'
    : 'items'
  return {
    text: `+${issues.length}`,
    label: `${issues.length} linked ${word}`,
    state: overallIssueState(issues),
    stack: false,
  }
}
