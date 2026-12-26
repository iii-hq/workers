/**
 * GitHub's own word that a pull request changed: the event of the `github`
 * worker, for pull requests this chat has a watch of. An event only says that
 * there is something to read.
 */
import type { SessionObserverInfo } from '@/lib/backend/observers'
import type { PullRequestRef } from '@/lib/chat-aside'
import { subscribeObserved } from '@/lib/observe-events'
import { type WatchState, type WatchTarget, watchTarget } from '@/lib/watches'

const WATCH = 'github::pr'
/** After this long without an event the timer is trusted more: the watch may
    leave checks out, or the worker may not see them. */
export const EVENTS_QUIET_MS = 120_000

/** Where a watched pull request's events come from. */
export type EventSource = Pick<WatchTarget, 'namespace'>

/** Whether this worker takes the observer for one that names its watch: it
    reads the args and a filter on the input, not one on the output. */
const namesWatch = (observer: SessionObserverInfo) =>
  watchTarget({
    ...observer,
    filters: { ...observer.filters, 'output.watch_id': undefined },
  }) !== null

/**
 * The pull requests whose event may be observed, by `pullRequestKey`. The
 * observer doesn't name the watch, or a watch the chat has given up would go
 * on for it. An older worker (no `holdsNews`) lets any observer do that, and
 * so does a newer one for a watch that nobody has named.
 */
export function watchedPullRequests(
  watches: Iterable<
    WatchTarget & {
      state: WatchState
      observers: readonly SessionObserverInfo[]
    }
  >,
): ReadonlyMap<string, EventSource> {
  const watched = new Map<string, EventSource>()
  for (const { prefix, namespace, state, observers } of watches) {
    if (prefix !== WATCH || !state.holdsNews || !state.thing) continue
    // `preparing`: nothing comes yet. `silent`: nobody knows whether it does.
    if (!state.live || state.status !== 'active' || state.silent) continue
    if (state.events && !state.events.includes('ci')) continue
    if (!observers.some(namesWatch)) continue
    watched.set(state.thing.toLowerCase(), { namespace })
  }
  return watched
}

interface PullRequestEvent {
  final_event?: boolean
  snapshot?: { merged?: boolean; state?: string | null }
}

type ToFollow = EventSource & { pr: PullRequestRef }

interface Followed extends EventSource {
  stop: () => void
  /** The observer delivers, and its watch goes on. */
  live: boolean
  heardAt: number
}

export function pullRequestEvents({
  onEvent,
  onLive,
}: {
  /** `over`: it was merged or closed. */
  onEvent: (key: string, over: boolean) => void
  /** The observer delivers from now on; what came before it didn't. */
  onLive: (key: string) => void
}) {
  const followed = new Map<string, Followed>()

  function start(key: string, { pr, namespace }: ToFollow) {
    let stopped = false
    let dispose = () => {}
    const entry: Followed = {
      namespace,
      live: false,
      heardAt: 0,
      stop: () => {
        stopped = true
        dispose()
      },
    }
    followed.set(key, entry)
    const heard = (live: boolean) => {
      entry.live = live
      entry.heardAt = Date.now()
    }
    subscribeObserved<PullRequestEvent | null>(
      `${WATCH}::on-event`,
      {
        namespace,
        args: {
          repo: pr.repo,
          number: pr.number,
          categories: ['ci', 'pr'],
          notifications: { profile: 'all' },
        },
      },
      (event) => {
        if (stopped) return
        heard(!event?.final_event)
        const { merged, state } = event?.snapshot ?? {}
        onEvent(key, merged === true || state === 'closed')
      },
      {
        handler: 'iii::console::pull-request-event',
        onState: (state) => {
          if (stopped) return
          heard(state === 'active')
          if (entry.live) onLive(key)
        },
      },
    ).then(
      (off) => {
        if (stopped) off()
        else dispose = off
      },
      // Without an observer the timer goes on as it did.
      () => {},
    )
  }

  return {
    /** Observes these and no others. One that was refused isn't asked for
        again until it has been left out once. */
    follow(wanted: ReadonlyMap<string, ToFollow>) {
      for (const [key, { namespace, stop }] of followed) {
        const source = wanted.get(key)
        // The namespace can become known only later.
        if (source && source.namespace === namespace) continue
        followed.delete(key)
        stop()
      }
      for (const [key, source] of wanted)
        if (!followed.has(key)) start(key, source)
    },
    /** Its events can be relied on now. */
    tells(key: string): boolean {
      const entry = followed.get(key)
      return !!entry?.live && Date.now() - entry.heardAt < EVENTS_QUIET_MS
    },
  }
}
