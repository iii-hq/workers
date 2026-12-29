import {
  focusManager,
  type Query,
  type QueryClient,
  type QueryKey,
  useInfiniteQuery,
  useQueries,
  useQuery,
  useQueryClient,
} from '@tanstack/react-query'
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { useWorkersChanged } from '@/hooks/use-workers-changed'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'
import type {
  FilesAnswer,
  ItemAnswer,
  ItemKind,
  ItemsChanged,
  Problem,
  Source,
} from '../types'
import { callWorker, findItemWorkers, problemOf } from './calls'
import { reading, wantFresh } from './fresh'
import type { ListPage } from './merge-lists'
import type { Place } from './places'
import { idsOf } from './read-list'

const ROOT = 'items'
const NO_WORKERS: string[] = []
/** Those that had lists, and have none at the moment: since when. */
const away = new Map<string, number>()
/** One that is away for longer was taken out, and doesn't only restart. */
const AWAY_MS = 5 * 60_000
const mayComeBack = (worker: string) =>
  Date.now() - (away.get(worker) ?? 0) < AWAY_MS

const WORKERS = [ROOT, 'workers']

/**
 * The workers that have lists. One that goes away stays among them, since it
 * mostly only restarts: its rows stay for some minutes, its calls say that it
 * is away, and all is read again once it is back.
 */
export function useItemWorkers() {
  const queries = useQueryClient()
  const query = useQuery({
    queryKey: WORKERS,
    queryFn: async () => {
      const there = await findItemWorkers()
      const known = queries.getQueryData<string[]>(WORKERS) ?? NO_WORKERS
      const back = there.flatMap((worker) => {
        const since = away.get(worker)
        return since !== undefined && away.delete(worker) ? [since] : []
      })
      for (const worker of known)
        if (!there.includes(worker) && !away.has(worker))
          away.set(worker, Date.now())
      if (back.length > 0) {
        void readMissed(queries, Math.min(...back))
      }
      return [...new Set([...known.filter(mayComeBack), ...there])].sort()
    },
    staleTime: 60_000,
    // Its functions may come later than the word that it is back.
    // And one that doesn't come back leaves with one of these readings.
    refetchInterval: ({ state }) =>
      state.data?.some((worker) => away.has(worker)) ? 10_000 : false,
  })
  useWorkersChanged({
    enabled: true,
    fnId: 'iii::console::items::workers',
    onChange: () => void queries.invalidateQueries({ queryKey: WORKERS }),
  })
  return { ...query, workers: query.data ?? NO_WORKERS }
}

export interface WorkerSource extends Source {
  worker: string
}

export const sourcesKey = (worker: string) => [ROOT, 'sources', worker]

export interface SourcesAnswer {
  sources: Source[]
  /** The accounts themselves couldn't be read, or not all of them. */
  problems?: Problem[] | null
  /**
   * What the worker looks after by itself while somebody observes its
   * `on-change`: nobody has to ask for that by the clock.
   */
  watches?: Watched[] | null
}
type Watched = 'item' | 'list'

const hasProblem = ({ data }: { data?: SourcesAnswer }) =>
  !!data?.problems?.length || !!data?.sources.some(({ problem }) => problem)

const workersThat = (
  watch: Watched,
  workers: readonly string[],
  results: readonly { data?: SourcesAnswer }[],
) => workers.filter((_, at) => results[at].data?.watches?.includes(watch))

/** The accounts and hosts of one kind of item. */
export function useItemSources(
  kind: ItemKind,
  workers: readonly string[],
  visible: boolean,
  // Not for one that only wants to know whether an account is there.
  looksAgain = true,
) {
  const queries = useQueryClient()
  return useQueries({
    queries: workers.map((worker) => ({
      queryKey: sourcesKey(worker),
      // A failure is kept like an answer: it stands there until the next
      // reading goes well, and the accounts known before stay.
      queryFn: async (): Promise<SourcesAnswer> => {
        try {
          return await callWorker<SourcesAnswer>(worker, 'sources')
        } catch (error) {
          const before = queries.getQueryData<SourcesAnswer>(sourcesKey(worker))
          return {
            sources: before?.sources ?? [],
            watches: before?.watches,
            problems: [problemOf(error)],
          }
        }
      },
      // Somebody signs in elsewhere and comes back: that has to be noticed.
      staleTime: ({ state }: Query<SourcesAnswer>) =>
        hasProblem(state) ? 10_000 : 5 * 60_000,
      refetchOnWindowFocus: ({ state }: Query<SourcesAnswer>) =>
        looksAgain && hasProblem(state) ? 'always' : true,
      refetchInterval: ({ state }: Query<SourcesAnswer>) =>
        looksAgain && visible && hasProblem(state) ? 60_000 : false,
      enabled: visible,
    })),
    combine: (results) => ({
      isPending: results.some((result) => result.isPending),
      /** The workers that look after it by themselves. */
      watching: {
        item: workersThat('item', workers, results),
        list: workersThat('list', workers, results),
      },
      failed: results.flatMap((result, index) =>
        (result.data?.problems ?? []).map((problem) => ({
          ...problem,
          worker: workers[index],
        })),
      ),
      sources: results.flatMap((result, index): WorkerSource[] =>
        (result.data?.sources ?? [])
          .filter((source) => source.kinds.includes(kind))
          .map((source) => ({ ...source, worker: workers[index] })),
      ),
    }),
  })
}

export const itemKey = (worker: string, id: string) => [
  ROOT,
  'item',
  worker,
  id,
]

/** What has been read already; asks for nothing itself. */
function useCached<Answer>(queryKey: QueryKey): Answer | undefined {
  const queries = useQueryClient()
  return useSyncExternalStore(
    (listener) => queries.getQueryCache().subscribe(listener),
    () => queries.getQueryData<Answer>(queryKey),
  )
}

export const useReadItem = (worker: string, id: string) =>
  useCached<ItemAnswer>(itemKey(worker, id))?.item

const LIVE_STATES = new Set(['open', 'draft'])
const isLive = ({ item }: ItemAnswer) => LIVE_STATES.has(item.state.category)

/**
 * Checks that run, a merge queue: that moves by itself, and a worker looks at
 * its service for it only every few minutes (`on-change`).
 */
function isMoving({ item: { checks, merge } }: ItemAnswer): boolean {
  return (
    !!checks?.running ||
    merge?.state === 'unknown' ||
    !!merge?.auto ||
    !!merge?.queue
  )
}

/** Not everything is told: another merge can give this one a conflict. */
const QUIET_MS = 5 * 60_000

/**
 * One item. What becomes of it comes as an event (`useItemsChange`). It is
 * asked for by the clock only where a reading went wrong, or where the worker
 * doesn't tell all of it (`isTold`): often while something is on its way, and
 * else now and then.
 */
export function useItem(
  worker: string,
  id: string,
  visible: boolean,
  isTold = false,
) {
  const queryKey = itemKey(worker, id)
  return useQuery({
    queryKey,
    queryFn: () =>
      reading(queryKey, (how) =>
        callWorker<ItemAnswer>(worker, 'read', { id, ...how }),
      ),
    enabled: visible,
    refetchInterval: ({ state: { data, status } }) => {
      if (!visible || !data || !isLive(data)) return false
      if (isTold && status !== 'error') return false
      return isMoving(data) || data.late || status === 'error'
        ? Math.max(data.refresh_after_ms, 15_000)
        : QUIET_MS
    },
    refetchOnWindowFocus: ({ state }) =>
      !state.data || state.isInvalidated || isLive(state.data),
    staleTime: 15_000,
    retry: false,
  })
}

export const itemFilesKey = (
  worker: string,
  id: string,
  headSha: string | undefined,
) => [ROOT, 'files', worker, id, headSha]

/** The changed files with their patches, for one commit. */
export function useItemFiles(
  worker: string,
  id: string,
  headSha: string | undefined,
  visible: boolean,
) {
  return useInfiniteQuery({
    queryKey: itemFilesKey(worker, id, headSha),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) =>
      callWorker<FilesAnswer>(worker, 'files', {
        id,
        patches: true,
        ...(headSha ? { head_sha: headSha } : {}),
        ...(pageParam ? { after: pageParam } : {}),
      }),
    getNextPageParam: (last) => last.next ?? undefined,
    enabled: visible,
    staleTime: Number.POSITIVE_INFINITY,
    retry: false,
  })
}

export const threadsKey = (
  worker: string,
  id: string,
  headSha: string | undefined,
) => [ROOT, 'threads', worker, id, headSha]

/**
 * The threads and ticks as they are now, without the patches: those can't
 * change for one commit, and are far more to send. Starts with what the first
 * part of the files had, and is read again after a write or an event.
 */
export function useItemThreads(
  worker: string,
  id: string,
  headSha: string | undefined,
  first: FilesAnswer | undefined,
  visible: boolean,
) {
  const queryKey = threadsKey(worker, id, headSha)
  return useQuery({
    queryKey,
    queryFn: () =>
      reading(queryKey, (how) =>
        callWorker<FilesAnswer>(worker, 'files', {
          id,
          ...(headSha ? { head_sha: headSha } : {}),
          ...how,
        }),
      ),
    initialData: first,
    enabled: visible && first !== undefined,
    // Said by others, and an event may have come while nobody looked.
    staleTime: 60_000,
    refetchOnWindowFocus: true,
    retry: false,
  })
}

/** What the code tab has read of them; asks for nothing itself. */
export function useReadThreads(
  worker: string,
  id: string,
  headSha: string | undefined,
): FilesAnswer | undefined {
  return useCached<FilesAnswer>(threadsKey(worker, id, headSha))
}

/** What has changed since the last reading; one for all who listen. */
const changes = new WeakMap<QueryClient, { ids: Set<string>; lists: boolean }>()

/** Reads all of it once: one change can come to several observers. */
function readChanged(
  queries: QueryClient,
  items: readonly string[],
  // Not for what is told of an open item alone.
  lists = true,
): void {
  const waiting = changes.get(queries)
  const change = waiting ?? { ids: new Set(), lists: false }
  const { ids: changed } = change
  for (const id of items) changed.add(id)
  change.lists ||= lists
  if (waiting) return
  changes.set(queries, change)
  setTimeout(() => {
    changes.delete(queries)
    const isIn = (page: ListPage | undefined) =>
      changed.has('') || idsOf(page).some((id) => changed.has(id))
    // Behind another window or tab it is only marked: coming back reads it.
    const refetchType = focusManager.isFocused() ? 'active' : 'none'
    void queries.invalidateQueries({
      refetchType,
      predicate: ({ queryKey, queryHash, state }) => {
        const [root, what, worker, id] = queryKey
        if (root !== ROOT) return false
        if (what === 'list')
          return (
            change.lists &&
            (Object.keys(id as object).length === 0 ||
              isIn(state.data as ListPage | undefined))
          )
        // The patches of a commit don't change; what is said about them does.
        const isIt =
          (what === 'item' || what === 'threads') &&
          (changed.has('') || changed.has(String(id)))
        // One that looks by itself has nothing from before its event, and
        // gives every window what it has just read. Another may still have
        // what it read a minute ago.
        const accounts = isIt
          ? queries.getQueryData<SourcesAnswer>(sourcesKey(String(worker)))
          : undefined
        if (isIt && !accounts?.watches?.length) wantFresh(queryHash)
        return isIt
      },
    })
  }, 300)
}

/** Failures of lists and accounts are kept like answers. */
const isFailed = ({ queryKey: [, what], state: { status, data } }: Query) =>
  status === 'error' ||
  (what === 'list' &&
    !!(data as ListPage | undefined)?.parts.some(({ failed }) => failed)) ||
  (what === 'sources' && hasProblem({ data: data as SourcesAnswer }))

const LISTS = ['list']
const ITEMS = ['item', 'threads']
/** With what a worker watches: it may be another version now. */
const ALL = ['sources', ...LISTS, ...ITEMS]

/**
 * Reads what may have been told while nobody listened: all that is older than
 * `since`, and what couldn't be read.
 */
const readMissed = (
  queries: QueryClient,
  since: number,
  parts: readonly string[] = ALL,
  // Mostly it is being read already, such as on coming back to the tab.
  cancelRefetch = false,
) =>
  queries.invalidateQueries(
    {
      queryKey: [ROOT],
      // Behind another tab it is only marked: coming back reads it.
      refetchType: focusManager.isFocused() ? 'active' : 'none',
      predicate: (query) =>
        isFailed(query) ||
        (parts.includes(query.queryKey[1] as string) &&
          query.state.dataUpdatedAt <= since),
    },
    { cancelRefetch },
  )

/** An observer stays active over a short drop, but hears nothing of it. */
export function useReadAfterDrop(): void {
  const queries = useQueryClient()
  useEffect(() => {
    let gone = false
    let wasThere = false
    let since: number | null = null
    let stop: (() => void) | undefined
    void getIiiClient().then((client) => {
      if (gone) return
      stop = client.addConnectionStateListener((state) => {
        if (state === 'connected') {
          // What was asked before the drop may never get its answer.
          if (since !== null) void readMissed(queries, since, ALL, true)
          wasThere = true
          since = null
        } else if (wasThere) since ??= Date.now()
      })
    })
    return () => {
      gone = true
      stop?.()
    }
  }, [queries])
}

const NOBODY: ReadonlySet<string> = new Set()

/** What is observed of a worker's `on-change`. */
export interface Observed {
  worker: string
  args: {
    kinds?: ItemKind[]
    /** Without them: what concerns the person. */
    places?: Place[]
    /** Open items, where the worker looks after them. */
    ids?: string[]
  }
}

/**
 * Reads again what a worker says has changed. For an open item `names` are
 * what it is called and what it was opened as, since a place can be renamed.
 *
 * Gives the workers that are heard now. Nobody observes while the page isn't
 * seen: the workers would ask their services for it all night.
 */
export function useItemsChange(
  observed: readonly Observed[],
  visible: boolean,
  names?: readonly string[],
): ReadonlySet<string> {
  const queries = useQueryClient()
  const isSeen = useSyncExternalStore(
    (listener) => focusManager.subscribe(listener),
    () => focusManager.isFocused(),
  )
  const [heard, setHeard] = useState(NOBODY)
  /** Those that were heard before, and since when they aren't. */
  const lost = useRef(new Map<string, number>())
  const own = useRef(names)
  useEffect(() => {
    own.current = names
  }, [names])
  // Each new observer costs its worker a question to the service.
  const sent = JSON.stringify(visible && isSeen ? observed : [])
  useEffect(() => {
    let gone = false
    const stops: (() => void)[] = []
    const active = new Set<string>()
    const onState = (worker: string, isActive: boolean) => {
      if (gone) return
      setHeard((before) => {
        if (before.has(worker) === isActive) return before
        const now = new Set(before)
        if (isActive) now.add(worker)
        else now.delete(worker)
        return now
      })
      const since = lost.current.get(worker)
      if (isActive) {
        active.add(worker)
        lost.current.delete(worker)
        // The rest has observers of its own, or none.
        if (since !== undefined)
          void readMissed(queries, since, own.current ? ITEMS : LISTS)
      } else if (active.delete(worker)) lost.current.set(worker, Date.now())
    }
    for (const { worker, args } of JSON.parse(sent) as Observed[])
      subscribeObserved<ItemsChanged>(
        `${worker}::items::on-change`,
        { args },
        ({ items }) => {
          if (gone) return
          const names = own.current
          // Observed by its id it is about that one, whatever it is called. A
          // list is told by its own observer.
          if (names && args.ids) readChanged(queries, names, false)
          // Without ids it isn't known which: all that is open.
          else if (items.length === 0) readChanged(queries, [''])
          else if (!names) readChanged(queries, items)
          else if (names.some((name) => items.includes(name)))
            readChanged(queries, names)
        },
        {
          handler: 'iii::console::items::change',
          onState: (state) => onState(worker, state === 'active'),
        },
      ).then(
        (stop) => (gone ? stop() : stops.push(stop)),
        () => {},
      )
    return () => {
      gone = true
      setHeard(NOBODY)
      for (const worker of active) lost.current.set(worker, Date.now())
      for (const stop of stops) stop()
    }
  }, [sent, queries])
  return heard
}
