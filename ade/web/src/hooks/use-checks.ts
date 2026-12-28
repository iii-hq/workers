import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react'
import {
  type GhRunner,
  ghSource,
  type PullRequestRef,
  type PullRequestRow,
  parsePullRequestUrl,
  withCounts,
} from '@/lib/chat-aside'
import {
  type KnownChecks,
  knownChecks,
  readSharedChecks,
  subscribeKnownChecks,
} from '@/lib/known-checks'
import { onScreen, useLiveChecks } from './use-live-checks'

/**
 * How the checks of the pull requests at `addresses` stand, all together, as
 * far as this page read them lately; null when it didn't. It reads nothing
 * itself: a list of thirty chats would use up the person's GitHub limit.
 */
export function useChecks(addresses: readonly string[]): KnownChecks | null {
  const joined = addresses.join('\n')
  const prs = useMemo(
    () =>
      joined
        .split('\n')
        .flatMap((address) => parsePullRequestUrl(address) ?? []),
    [joined],
  )
  // As text: the same numbers read again draw nothing again.
  const read = () => JSON.stringify(knownChecks(prs))
  // Twice: Markdown is drawn to a string too.
  const text = useSyncExternalStore(subscribeKnownChecks, read, read)
  return useMemo(() => JSON.parse(text), [text])
}

/** How many pull requests one chat keeps reading: one `gh` call each, up to
    three times a minute, of the 5,000 an hour GitHub gives a person. */
export const FOLLOWED_AT_MOST = 5

const asRow = (pr: PullRequestRef): PullRequestRow => ({
  ...pr,
  title: '',
  state: 'open',
  checks: null,
  counts: null,
  additions: null,
  deletions: null,
  autoMerge: false,
  headRefName: null,
  mentioned: false,
})

/**
 * Keeps the checks of a chat's open pull requests read while the chat is on
 * screen, for `useChecks` everywhere on the page. The newest come last in
 * `open`; of many only those are read.
 */
export function useFollowChecks({
  open,
  gh,
  since,
  shown,
}: {
  open: readonly PullRequestRef[]
  /** Null while GitHub can't be asked. */
  gh: (() => Promise<GhRunner | null>) | null
  /** Changes when there may be a new push. */
  since: string
  /** The chat, if it is drawn. */
  shown: () => HTMLElement | null
}): void {
  const key = JSON.stringify(open.slice(-FOLLOWED_AT_MOST))
  const start = useMemo<PullRequestRow[]>(
    () => (JSON.parse(key) as PullRequestRef[]).map(asRow),
    [key],
  )
  const [read, setRead] = useState({ start, rows: start })
  const rows = read.start === start ? read.rows : start
  const readOne = (pr: PullRequestRef) =>
    readSharedChecks(pr, async () => {
      const runner = await gh?.()
      return runner ? ghSource(runner).checks(pr.repo, pr.number) : null
    })
  const latest = useRef({ readOne, shown })
  useLayoutEffect(() => {
    latest.current = { readOne, shown }
  })
  const on = gh !== null
  // The rounds below only begin after twenty seconds.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `since` asks again
  useEffect(() => {
    if (!on || !onScreen(latest.current.shown())) return
    for (const pr of start) void latest.current.readOne(pr)
  }, [on, start, since])
  useLiveChecks({
    rows,
    since,
    read: on ? readOne : null,
    onCounts: (counts) => setRead({ start, rows: withCounts(rows, counts) }),
    // Whether it is still open is for the caller to say, through `open`.
    onSettled: () => {},
    shown,
  })
}
