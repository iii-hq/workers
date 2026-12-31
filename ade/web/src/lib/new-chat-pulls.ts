/**
 * The pull requests of the chosen project that wait for the person, as rows of
 * an empty new chat. The github worker says which (`github::pending`), for
 * whoever gh is signed in as.
 */
import type { IiiClient } from '@/lib/iii-client'
import type { Conversation } from '@/types/chat'
import { type PullRow, shortHash } from './new-chat-rows'

const PENDING_FN = 'github::pending'
/** It asks GitHub, which can take a while. */
const TIMEOUT_MS = 30_000
/** Not asked again sooner, whatever the worker says. */
const AT_LEAST_MS = 120_000
/** A page has what was updated last. Three are enough for the newest of each
 *  reason, and more would cost the hour's points. */
const PAGES = 3
const HOST = 'github.com'

/** Its reasons that a row is made of, in their order. */
const KIND_OF = {
  checks: 'pull-checks',
  changes: 'pull-changes',
  reply: 'pull-reply',
  review: 'pull-review',
} as const satisfies Record<string, PullRow['kind']>

interface Card {
  kind?: unknown
  repo?: unknown
  number?: unknown
  title?: unknown
  updated_at?: unknown
  pr?: { head_sha?: unknown; checks?: { failed?: unknown } | null } | null
  waits?: { reason?: unknown; at?: unknown } | null
}

const isReason = (value: unknown): value is keyof typeof KIND_OF =>
  typeof value === 'string' && Object.hasOwn(KIND_OF, value)

const timeOf = (value: unknown): number => {
  const at = typeof value === 'string' ? Date.parse(value) : Number.NaN
  return Number.isFinite(at) ? at : 0
}

interface Answer {
  host?: unknown
  /** An older answer, because GitHub gave no new one. */
  late?: unknown
  next?: unknown
  refresh_ms?: unknown
  repos?: unknown
}

/** The rows of an answer, the ones updated last first. */
export function pullRows(answer: Answer | null): PullRow[] {
  // Another host has other repositories of the same names.
  if (answer?.host !== HOST || answer.late) return []
  const { repos } = answer
  const cards: Card[] = (Array.isArray(repos) ? repos : []).flatMap(
    (repo) => repo?.items ?? [],
  )
  const found = cards.flatMap((card): { updated: number; row: PullRow }[] => {
    const reason = card?.waits?.reason
    const { repo, number, title } = card ?? {}
    if (card?.kind !== 'pr' || !isReason(reason)) return []
    if (typeof repo !== 'string' || !/^[\w.-]+\/[\w.-]+$/.test(repo)) return []
    if (!Number.isSafeInteger(number)) return []
    // One that was only cancelled counts as well there.
    if (reason === 'checks' && !Number(card.pr?.checks?.failed)) return []
    // A failure is its commit's, the rest is what somebody wrote or asked.
    const what = reason === 'checks' ? card.pr?.head_sha : card.waits?.at
    const row: PullRow = {
      group: 'waiting',
      kind: KIND_OF[reason],
      key: `${KIND_OF[reason]}:${shortHash(`${repo}#${number}`)}:${shortHash(String(what ?? ''))}`,
      title: `#${number} ${typeof title === 'string' ? title : ''}`.trim(),
      // Nobody says when a check failed, and a comment is not that.
      at: timeOf(card.waits?.at),
      // Made here: what is opened is never an address from an answer.
      url: `https://${HOST}/${repo}/pull/${number}`,
    }
    return [{ updated: timeOf(card.updated_at), row }]
  })
  return found.sort((a, b) => b.updated - a.updated).map(({ row }) => row)
}

/** The chat a pull request is linked to (`metadata.linked_items`), if any. */
export function chatOfPull(
  url: string,
  conversations: readonly Conversation[],
): string | undefined {
  const page = url.toLowerCase()
  return conversations.find((chat) => {
    const items = chat.sessionMetadata?.linked_items
    return (
      Array.isArray(items) &&
      items.some(
        (item) =>
          typeof item?.url === 'string' && item.url.toLowerCase() === page,
      )
    )
  })?.id
}

/** What waits, and whether there is more than was read. */
export interface Pulls {
  rows: PullRow[]
  hasMore: boolean
}

interface Read {
  /** Not before this is GitHub asked again. */
  next: number
  pulls: Promise<Pulls>
}
const reads = new Map<string, Read>()

/** The rows of these repositories; asked at most once in two minutes. */
export function readPulls(
  client: Pick<IiiClient, 'call'>,
  repos: readonly string[],
  now = Date.now(),
): Promise<Pulls> {
  const name = [...repos].sort().join(' ')
  const known = reads.get(name)
  if (known && now < known.next) return known.pulls
  const read: Read = { next: now + AT_LEAST_MS, pulls: pages() }
  reads.set(name, read)
  return read.pulls

  async function pages(): Promise<Pulls> {
    const rows: PullRow[] = []
    let before: string | undefined
    try {
      for (let page = 0; page < PAGES; page++) {
        const answer = await client.call<Answer | null>(
          PENDING_FN,
          { repos, ...(before ? { before } : {}) },
          { timeoutMs: TIMEOUT_MS },
        )
        const wait = answer?.refresh_ms
        if (typeof wait === 'number' && wait > AT_LEAST_MS)
          read.next = Math.max(read.next, now + wait)
        rows.push(...pullRows(answer))
        before = typeof answer?.next === 'string' ? answer.next : undefined
        if (!before) break
      }
    } catch {
      // No worker, nobody signed in, GitHub away: what was read stands.
    }
    // One updated between two pages can be on both.
    const once = new Map(rows.map((row) => [row.key, row]))
    return { rows: [...once.values()], hasMore: before !== undefined }
  }
}

/** `owner/name` from a GitHub remote URL (https, scp-style or ssh://). */
function parseGithubRemote(remote: string): string | null {
  const match =
    /^(?:https:\/\/(?:[^@/]+@)?|ssh:\/\/git@|git@)github\.com(?::\d+)?[:/]([\w.-]+)\/([\w.-]+?)(?:\.git)?\/?$/.exec(
      remote.trim(),
    )
  return match ? `${match[1]}/${match[2]}`.toLowerCase() : null
}

/** Where a folder's pull requests are: its own repository, and the one it was
 *  forked from. From `git config --get-regexp`. */
export function reposOf(config: string): string[] {
  const repos = config.split('\n').flatMap((line) => {
    const url = /^remote\.(?:origin|upstream)\.url (.+)$/.exec(line)?.[1]
    return (url && parseGithubRemote(url)) || []
  })
  return [...new Set(repos)].sort()
}

/** Asks git for them, once for a folder. */
export async function readRepos(
  client: Pick<IiiClient, 'call'>,
  folder: string,
): Promise<string[]> {
  const out = await client.call<{ exit_code: number | null; stdout: string }>(
    'shell::exec',
    {
      command: 'git',
      args: ['config', '--get-regexp', '^remote\\.(origin|upstream)\\.url$'],
      cwd: folder,
      timeout_ms: 15_000,
    },
  )
  return out.exit_code === 0 ? reposOf(out.stdout) : []
}

/** Tests: as after a reload. */
export const forgetPulls = (): void => reads.clear()
