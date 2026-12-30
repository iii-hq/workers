/**
 * The pull requests of the chat's repository, for the composer's `#` menu.
 *
 * The repository is the one `gh` would take in the folder: its `upstream` on
 * GitHub before its `origin`, so a fork offers the pull requests it works on.
 * Its open pull requests are one `github::pr::list` call (one run of `gh`),
 * kept for a minute and filtered here, so typing asks for nothing. A number
 * that is not among them is one `github::pr::view`.
 */

import { type CallFn, callOr } from '@/lib/attachments/shared'
import {
  type GhPullRequest,
  type PullRequestState,
  parseGithubRemote,
  parsePullRequestUrl,
  prState,
} from '@/lib/chat-aside'

export const PULL_REQUEST_LIST_ID = 'github::pr::list'
export const PULL_REQUEST_VIEW_ID = 'github::pr::view'

/** The newest open pull requests one menu knows: a page of GitHub's answer. */
export const PULL_REQUEST_LIMIT = 100
/** Rows the menu gives them beside files; the files keep the rest. */
export const PULL_REQUEST_ROWS = 5
/** Rows behind a bare `#`, where there is nothing else. */
const PULL_REQUEST_BROWSE_ROWS = 12
/** GitHub's own limit. */
const TITLE_LIMIT = 256
const CACHE_TTL_MS = 60_000
const CACHE_MAX_ENTRIES = 64

export interface PullRequestHit {
  number: number
  title: string
  /** `https://github.com/<owner>/<name>/pull/<number>`, nothing else. */
  url: string
  state: PullRequestState
  author: string | null
}

/** What the composer is handed. Neither call rejects. */
export interface PullRequestSearch {
  /** The open ones, newest first; null without a repository or an answer. */
  list(): Promise<PullRequestHit[] | null>
  /** One by its number, in any state. */
  find(number: number): Promise<PullRequestHit | null>
}

interface CacheEntry {
  at: number
  answer: Promise<unknown>
}

const cache = new Map<string, CacheEntry>()

/** A failure is kept as null too: without a login, not every menu runs `gh`. */
function cached<T>(
  key: string,
  ask: () => Promise<T | null>,
): Promise<T | null> {
  const hit = cache.get(key)
  if (hit && Date.now() - hit.at < CACHE_TTL_MS) {
    return hit.answer as Promise<T | null>
  }
  const answer = ask().catch((err: unknown) => {
    console.warn('[console] no pull requests for the # menu', err)
    return null
  })
  cache.delete(key)
  cache.set(key, { at: Date.now(), answer })
  if (cache.size > CACHE_MAX_ENTRIES) {
    const oldest = cache.keys().next().value
    if (oldest !== undefined) cache.delete(oldest)
  }
  return answer
}

async function readRepo(
  call: CallFn,
  workingDir: string,
): Promise<string | null> {
  const out = (await call('shell::exec', {
    command: 'git',
    args: ['remote', '-v'],
    cwd: workingDir,
    timeout_ms: 15_000,
  })) as { exit_code?: number | null; stdout?: string } | null
  if (out?.exit_code !== 0) return null
  const remotes = new Map<string, string>()
  for (const line of (out.stdout ?? '').split('\n')) {
    const [, name, url] = /^(\S+)\t(.+) \(fetch\)/.exec(line) ?? []
    const repo = url && parseGithubRemote(url)
    if (name && repo) remotes.set(name, repo)
  }
  for (const name of ['upstream', 'github', 'origin']) {
    const repo = remotes.get(name)
    if (repo) return repo
  }
  return null
}

/**
 * One pull request as `gh` prints it. The address goes into the message, so
 * it is rebuilt from its checked parts; one that is not this pull request's
 * on GitHub drops the row.
 */
export function pullRequestHit(raw: unknown): PullRequestHit | null {
  const pr = raw as
    | (Partial<GhPullRequest> & { author?: { login?: unknown } | null })
    | null
  if (
    typeof pr?.title !== 'string' ||
    typeof pr.url !== 'string' ||
    typeof pr.state !== 'string'
  ) {
    return null
  }
  const ref = parsePullRequestUrl(pr.url)
  if (!ref || ref.number !== pr.number) return null
  const title = [...pr.title]
  const login = pr.author?.login
  return {
    number: ref.number,
    title:
      title.length > TITLE_LIMIT
        ? `${title.slice(0, TITLE_LIMIT).join('')}…`
        : pr.title,
    url: ref.url,
    state: prState({ state: pr.state, isDraft: pr.isDraft }),
    author: typeof login === 'string' && login ? login : null,
  }
}

/** The pull requests of one working directory's repository. */
export function createPullRequestSearch(
  workingDir: string,
  invoke?: CallFn,
): PullRequestSearch {
  const call = callOr(invoke)
  const inRepo = async <T>(
    what: string,
    ask: (repo: string) => Promise<T | null>,
  ): Promise<T | null> => {
    const repo = await cached(`repo\n${workingDir}`, () =>
      readRepo(call, workingDir),
    )
    return repo ? cached(`${what}\n${repo}`, () => ask(repo)) : null
  }
  return {
    list: () =>
      inRepo('list', async (repo) => {
        const out = (await call(PULL_REQUEST_LIST_ID, {
          repo,
          limit: PULL_REQUEST_LIMIT,
        })) as { value?: unknown } | null
        return Array.isArray(out?.value)
          ? out.value.flatMap((raw) => pullRequestHit(raw) ?? [])
          : null
      }),
    find: (number) =>
      inRepo(`view ${number}`, async (repo) => {
        const out = (await call(PULL_REQUEST_VIEW_ID, {
          repo,
          number,
        })) as { value?: unknown } | null
        return pullRequestHit(out?.value)
      }),
  }
}

/** `#123`: a pull request's number rather than a word. */
export function isPullRequestNumber(query: string): boolean {
  return /^[1-9]\d{0,8}$/.test(query)
}

/** `#fff`, `#00ff88`: a colour, also where it spells a word (`#add`). */
const COLOUR = /^(?:[\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/i

/**
 * The rows for what was typed after `#`: numbers that start with it, the
 * whole number first, or titles with every word of it (`fix-login`). The
 * newest ones while nothing is typed.
 */
export function matchPullRequests(
  query: string,
  pulls: readonly PullRequestHit[],
): PullRequestHit[] {
  if (query === '') return pulls.slice(0, PULL_REQUEST_BROWSE_ROWS)
  if (isPullRequestNumber(query)) {
    const whole = Number(query)
    return pulls
      .filter((pull) => String(pull.number).startsWith(query))
      .sort((a, b) => Number(b.number === whole) - Number(a.number === whole))
      .slice(0, PULL_REQUEST_ROWS)
  }
  if (COLOUR.test(query)) return []
  const words = query.toLowerCase().split(/[-_]+/).filter(Boolean)
  if (words.length === 0) return []
  return pulls
    .filter((pull) => {
      const title = pull.title.toLowerCase()
      return words.every((word) => title.includes(word))
    })
    .slice(0, PULL_REQUEST_ROWS)
}

/** Test seam: drop every cached answer. */
export function __resetPullRequestCacheForTests(): void {
  cache.clear()
}
