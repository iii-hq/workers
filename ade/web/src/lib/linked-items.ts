/**
 * What a chat is linked to (`harness::link`): pull requests, issues, tickets,
 * or anything a worker names. The links are in the session's metadata
 * (`linked_items`), so a chat's row and its panel read them from the
 * conversation they already have; writing goes through the harness, which
 * keeps two writers from losing each other's link. How the items stand is the
 * harness's to say (`harness::links`).
 */
import {
  type PullRequestRef,
  parsePullRequestUrl,
  sideChatOf,
} from '@/lib/chat-aside'
import { getIiiClient, type IiiClient } from '@/lib/iii-client'
import { readItemAddress } from '@/lib/item-address'
import type { CheckCounts } from '@/lib/pull-request-checks'
import type { Conversation } from '@/types/chat'

export const LINKED_ITEMS_KEY = 'linked_items'
export const LINK_FUNCTION_ID = 'harness::link'
export const UNLINK_FUNCTION_ID = 'harness::unlink'
export const LINKS_FUNCTION_ID = 'harness::links'
/** The same for many chats at once, only how the items stand. */
export const LINKS_STANDING_FUNCTION_ID = 'harness::links::standing'
/** Says which items of a chat to read again, never how they stand. */
export const LINKS_CHANGED_FUNCTION_ID = 'harness::links::on-changed'

const STATES = ['open', 'draft', 'merged', 'closed'] as const
export type LinkedItemCategory = (typeof STATES)[number]

export const STATE_LABEL: Record<LinkedItemCategory, string> = {
  open: 'Open',
  draft: 'Draft',
  merged: 'Merged',
  closed: 'Closed',
}

export interface LinkedItem {
  /** One spelling per item, such as `issue:gitlab.com/acme/shop#7`. */
  id: string
  /** `pull_request`, `issue`, or a worker's own word. */
  kind: string
  /** `github`, `gitlab`, `jira`, `linear`, `kanban`… */
  provider: string
  host: string
  scope: string
  key: string
  /** The key as people write it: `#482`, `!12`, `SHOP-7`. */
  label: string
  url?: string
  title?: string
  state?: { category: LinkedItemCategory; name?: string }
  /** How its checks stood when the item was last read. */
  checks?: CheckCounts
  /** When that was, where the engine says it. */
  readAtMs?: number
  /** When it was linked to this chat. */
  linkedAtMs?: number
  /** The stack a pull request is part of. */
  stack?: LinkedItemStack
}

export interface LinkedItemStack {
  /** The same for every pull request of the stack. */
  id: string
  /** How many pull requests it has, linked to this chat or not. */
  size: number
  /** 1 is the lowest, the one that merges first. */
  position?: number
}

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value ? value : undefined

const count = (value: unknown): number | undefined =>
  Number.isSafeInteger(value) && Number(value) > 0 ? Number(value) : undefined

/** Undefined for one without checks, and for numbers that don't add up. */
function parseChecks(raw: unknown): CheckCounts | undefined {
  const { total, passed, failed, running } = (raw ?? {}) as Record<
    string,
    unknown
  >
  const counts = {
    total: count(total) ?? 0,
    passed: count(passed) ?? 0,
    failed: count(failed) ?? 0,
    running: count(running) ?? 0,
  }
  const sum = counts.passed + counts.failed + counts.running
  return sum > 0 && sum === counts.total ? counts : undefined
}

function parseStack(raw: unknown): LinkedItemStack | undefined {
  const { id, size, position } = (raw ?? {}) as Record<string, unknown>
  const name = text(id)
  const total = count(size)
  return name && total
    ? { id: name, size: total, position: count(position) }
    : undefined
}

function parseState(raw: unknown): LinkedItem['state'] {
  const { category, name } = (raw ?? {}) as Record<string, unknown>
  const known = STATES.find((state) => state === category)
  return known && { category: known, name: text(name) }
}

function parseItem(raw: unknown): LinkedItem | null {
  if (!raw || typeof raw !== 'object') return null
  const item = raw as Record<string, unknown>
  const id = text(item.id)
  const kind = text(item.kind)
  const key = text(item.key)
  if (!id || !kind || !key) return null
  const url = text(item.url)
  return {
    id,
    kind,
    key,
    provider: text(item.provider) ?? '',
    host: text(item.host) ?? '',
    scope: text(item.scope) ?? '',
    label: text(item.label) ?? key,
    // Metadata is anybody's to write: only a web page is ever opened.
    url: url && /^https?:\/\//i.test(url) ? url : undefined,
    title: text(item.title),
    state: parseState(item.state),
    checks: parseChecks(item.checks),
    readAtMs: count(item.read_at_ms),
    linkedAtMs: count(item.linked_at_ms),
    stack: parseStack(item.stack),
  }
}

function parseItems(list: unknown): LinkedItem[] {
  const items = new Map<string, LinkedItem>()
  for (const entry of Array.isArray(list) ? list : []) {
    const item = parseItem(entry)
    if (item && !items.has(item.id)) items.set(item.id, item)
  }
  return [...items.values()]
}

/**
 * The chat's linked items, each once, in the order they were linked: what the
 * metadata says of them.
 */
export function linkedItems(
  conversation: Pick<Conversation, 'sessionMetadata'> | null | undefined,
): LinkedItem[] {
  return parseItems(conversation?.sessionMetadata?.[LINKED_ITEMS_KEY])
}

/** How a linked item stands, without what names it. */
export type LinkReading = Pick<
  LinkedItem,
  'id' | 'title' | 'state' | 'checks' | 'stack' | 'readAtMs'
>

function parseReading(raw: unknown): LinkReading | null {
  const item = (raw ?? {}) as Record<string, unknown>
  const id = text(item.id)
  return id
    ? {
        id,
        title: text(item.title),
        state: parseState(item.state),
        checks: parseChecks(item.checks),
        stack: parseStack(item.stack),
        readAtMs: count(item.read_at_ms),
      }
    : null
}

/** The most chats one call of `harness::links::standing` takes. */
export const STANDING_LIMIT = 200

/**
 * How the linked items of many chats stand, by chat. One that nobody read
 * anything for, and one that is gone, is left out.
 */
export async function readLinkStandings(
  client: Pick<IiiClient, 'call'>,
  sessionIds: readonly string[],
): Promise<Map<string, LinkReading[]>> {
  const answer = await client.call<{ sessions?: unknown } | null>(
    LINKS_STANDING_FUNCTION_ID,
    { session_ids: sessionIds },
    // One lost with the socket must not hold up the ones after it.
    { timeoutMs: 10_000 },
  )
  // An answer without the list says nothing about any chat.
  if (!Array.isArray(answer?.sessions)) {
    throw new Error(`${LINKS_STANDING_FUNCTION_ID} answered no list of chats`)
  }
  const standings = new Map<string, LinkReading[]>()
  for (const raw of answer.sessions) {
    const { session_id: id, items } = (raw ?? {}) as Record<string, unknown>
    if (typeof id !== 'string' || !Array.isArray(items)) continue
    standings.set(
      id,
      items.flatMap((item) => parseReading(item) ?? []),
    )
  }
  return standings
}

/** The chat's linked items with how they stand, as the harness read them. */
export async function readLinkedItems(
  sessionId: string,
): Promise<LinkedItem[]> {
  const client = await getIiiClient()
  const answer = await client.call<{ items?: unknown } | null>(
    LINKS_FUNCTION_ID,
    { session_id: sessionId },
  )
  return parseItems(answer?.items)
}

/**
 * `items` of the metadata with what was `read` of them. The metadata says what
 * is linked: one that was only read is not, and one nobody read stays as it is.
 */
export function withReadings(
  items: LinkedItem[],
  read: readonly LinkReading[],
): LinkedItem[] {
  if (read.length === 0) return items
  const readings = new Map(read.map((item) => [item.id, item]))
  return items.map((item) => {
    const reading = readings.get(item.id)
    if (!reading) return item
    const { title = item.title, state = item.state } = reading
    const { checks, stack, readAtMs } = reading
    return { ...item, title, state, checks, stack, readAtMs }
  })
}

export const isPullRequest = (item: LinkedItem) => item.kind === 'pull_request'

/** The service's own word for where it stands, else ours. */
export const linkedItemState = (item: LinkedItem): string | null =>
  item.state ? (item.state.name ?? STATE_LABEL[item.state.category]) : null

/** Closed without the work being done: it must not look finished. */
export const isDropped = (item: LinkedItem) =>
  item.state?.category === 'closed' &&
  /^(not planned|duplicate)$/i.test(item.state.name ?? '')

/**
 * The conversation that holds the links of `conversation`: the root of its
 * tree, or the conversation of a side chat, as the harness keeps them, as far
 * up as this tab knows.
 */
export function linkHolder<
  T extends Pick<Conversation, 'id' | 'parentId' | 'sessionMetadata'>,
>(conversation: T, conversations: readonly T[]): T {
  let holder = conversation
  const seen = new Set<string>()
  while (!seen.has(holder.id)) {
    seen.add(holder.id)
    const aboveId = holder.parentId ?? sideChatOf(holder)
    const above = aboveId && conversations.find(({ id }) => id === aboveId)
    if (!above) break
    holder = above
  }
  return holder
}

/**
 * Whether an address is the item's own page or, for a pull request or an
 * issue, another one of it: its files tab, a comment, a ticket over its board.
 * What is below another page, such as a whole repository, is something else.
 */
export function isPageOf(item: LinkedItem, address: string): boolean {
  const own = item.url?.toLowerCase()
  if (!own) return false
  const other = address.toLowerCase()
  if (other === own) return true
  if (!isPullRequest(item) && item.kind !== 'issue') return false
  return (
    readItemAddress(address)?.page.toLowerCase() === own ||
    (other.startsWith(own) && /^[/?#]/.test(other.slice(own.length)))
  )
}

/** The pull request `gh` can read, when the item is one on github.com. */
export function githubPullRequest(item: LinkedItem): PullRequestRef | null {
  const pr = item.url ? parsePullRequestUrl(item.url) : null
  return pr && githubPullRequestId(pr) === item.id ? pr : null
}

/**
 * Where an item that says it is on GitHub leads, when that is not github.com:
 * an Enterprise server, or a site that only claims to be it. Anybody can write
 * a session's metadata.
 */
export function foreignHost({
  provider,
  url,
}: Pick<LinkedItem, 'provider' | 'url'>): string | undefined {
  if (provider !== 'github' || !url) return undefined
  try {
    const { host } = new URL(url)
    return host === 'github.com' ? undefined : host
  } catch {
    // No browser opens it either.
    return undefined
  }
}

export const isFinished = ({ state }: LinkedItem) =>
  state?.category === 'merged' || state?.category === 'closed'

/** The newest link first, and finished work after everything else. */
export function newestOpenFirst(items: readonly LinkedItem[]): LinkedItem[] {
  const newest = [...items].reverse()
  return [
    ...newest.filter((item) => !isFinished(item)),
    ...newest.filter(isFinished),
  ]
}

/** Linked pull requests the panel reads at most: each takes a call or two. */
export const LINKED_PR_LIMIT = 10

/** The linked pull requests `gh` can read, in the order of their rows. */
export function linkedPullRequests(
  items: readonly LinkedItem[],
): PullRequestRef[] {
  return newestOpenFirst(items)
    .map(githubPullRequest)
    .filter((ref) => ref !== null)
}

/** The id `harness::link` gives a pull request on github.com. */
export function githubPullRequestId(pr: { repo: string; number: number }) {
  return `pull_request:github.com/${pr.repo.toLowerCase()}#${pr.number}`
}

/**
 * What typed text links: an address as it is, and `482`, `#482` or
 * `gh pr checkout 482` as that pull request of the folder's own GitHub
 * repository. Nothing typed says nothing.
 */
export function readLinkInput(
  typed: string,
  repo: string | null,
): { url: string } | { error: string } | null {
  const value = typed.trim().replace(CHECKOUT, '')
  if (!value) return null
  if (/^https?:\/\/\S+$/i.test(value)) return { url: value }
  const number = Number(/^#?(\d+)$/.exec(value)?.[1])
  if (!Number.isSafeInteger(number) || number < 1) {
    return {
      error: repo
        ? 'Paste an address, or type a number such as 123 or #123.'
        : 'Paste the whole address, starting with https://.',
    }
  }
  return repo
    ? { url: `https://github.com/${repo}/pull/${number}` }
    : {
        error:
          'Paste the whole address: this chat’s folder has no GitHub repository the number could belong to.',
      }
}

const CHECKOUT = /^gh\s+(?:pr\s+)?(?:checkout|co)\s+/i

/**
 * How many rows the Context panel adds for what is linked, on top of what
 * the engine gathered (`listed`: the ids of the pull requests it shows).
 */
export function linkedExtra(
  items: readonly LinkedItem[],
  gathered: {
    pullRequests: readonly { repo: string; number: number }[]
    links: readonly { url: string }[]
  },
): number {
  const listed = new Set(gathered.pullRequests.map(githubPullRequestId))
  const own = items.filter((item) => !listed.has(item.id)).length
  // An address that is linked has its row there, not among the links.
  return (
    own -
    gathered.links.filter(({ url }) =>
      items.some((item) => isPageOf(item, url)),
    ).length
  )
}

/** A person links it: an earlier unlink no longer holds. */
export async function linkItem(sessionId: string, url: string): Promise<void> {
  const client = await getIiiClient()
  await client.call(LINK_FUNCTION_ID, {
    session_id: sessionId,
    items: [{ url }],
    source: 'manual',
  })
}

export async function unlinkItem(sessionId: string, id: string): Promise<void> {
  const client = await getIiiClient()
  await client.call(UNLINK_FUNCTION_ID, { session_id: sessionId, items: [id] })
}

/**
 * An engine's error as a person reads it: without its `code: ` prefixes. The
 * SDK rejects with the plain `{ code, message }` it got, not with an `Error`.
 */
export function linkErrorText(error: unknown): string {
  const message =
    error && typeof error === 'object' && 'message' in error
      ? error.message
      : error
  return (
    (text(message) ?? '').replace(/^.*?harness\/\w+: /, '') ||
    'The engine did not say why.'
  )
}
