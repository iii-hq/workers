/**
 * What arrived last, of every bucket or of one: read when a page asks, read again when the worker says that something
 * changed. The pages of one VM share it, so going into a bucket and back reads nothing twice.
 */
import { batch, createEffect, createSignal, iii, onCleanup } from '@iii-dev/native-ui'
import { type Bucket, CHANGED, type Failure, failureOf, type Latest, type LatestBucket, missing, storage } from './api'

/** The most files of a wall, and of one answer. */
const MOST = 5_000
const PAGE = 200

export interface Wall {
  files(): readonly Latest[]
  buckets(): readonly LatestBucket[]
  /** Nothing was answered yet. */
  loading(): boolean
  /** The worker has no such function, or it is turned off. */
  older(): boolean
  failure(): Failure | null
  /** How many arrived while the page was held still. */
  waiting(): number
  /** The next files, when the end of the wall is near. */
  more(): void
  again(): Promise<void>
  /** What arrived meanwhile is shown. */
  show(): void
  /** While `still` says so, what arrives waits. */
  hold(still: boolean): void
}

const placeOf = (f: Latest) => `${f.bucket}/${f.key}`
const idOf = (f: Latest) => `${placeOf(f)}/${f.etag}`
const written = (f: Latest) => Date.parse(f.last_modified)

/** `bucket`: only its files. `per`: at most so many of each bucket, for the covers. */
export function useWall({ bucket, per }: { bucket?: string; per?: number } = {}): Wall {
  const [files, setFiles] = createSignal<readonly Latest[]>([])
  const [buckets, setBuckets] = createSignal<readonly LatestBucket[]>([])
  const [loading, setLoading] = createSignal(true)
  const [older, setOlder] = createSignal(false)
  const [failure, setFailure] = createSignal<Failure | null>(null)
  const [held, setHeld] = createSignal<readonly Latest[] | null>(null)
  let next: string | null = null
  let nextHeld: string | null = null
  let still = false
  let live = true
  let turn = 0
  let paging = false
  onCleanup(() => {
    live = false
  })

  const ask = (before?: string, refresh = false) =>
    storage.latest({
      limit: PAGE,
      ...(bucket ? { buckets: [bucket] } : {}),
      ...(per ? { per_bucket: per } : {}),
      ...(before ? { before } : {}),
      refresh,
    })

  /**
   * The newest again, before the older ones that are there already: nobody's place in the wall goes away, and a change
   * costs one question. A file deleted further down stays until `again`, which starts over.
   */
  const read = async (over = false) => {
    const mine = ++turn
    try {
      const first = await ask(undefined, over)
      const end = first.objects[first.objects.length - 1]
      const has = new Set(first.objects.map(placeOf))
      const older =
        over || !first.next_cursor ? [] : files().filter((f) => !has.has(placeOf(f)) && written(f) <= written(end))
      const all = [...first.objects, ...older]
      const cursor = older.length ? next : first.next_cursor
      if (!live || mine !== turn) return
      batch(() => {
        setBuckets(first.buckets)
        setLoading(false)
        setFailure(null)
        setOlder(false)
        const known = new Set(files().map(idOf))
        if (still && files().length && all.some((f) => !known.has(idOf(f)))) {
          nextHeld = cursor
          setHeld(all)
        } else {
          next = cursor
          setHeld(null)
          setFiles(all)
        }
      })
    } catch (why) {
      if (!live || mine !== turn) return
      const f = failureOf(why)
      batch(() => {
        setLoading(false)
        if (missing(f) || f.code === 'LATEST_OFF') setOlder(true)
        else setFailure(f)
      })
    }
  }

  const more = async () => {
    if (paging || !next || files().length >= MOST) return
    paging = true
    const mine = turn
    try {
      const page = await ask(next)
      if (!live || mine !== turn) return
      const known = new Set(files().map(idOf))
      next = page.next_cursor
      setFiles([...files(), ...page.objects.filter((f) => !known.has(idOf(f)))])
    } catch (why) {
      iii.reportError(why)
    } finally {
      paging = false
    }
  }

  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) return
    const off = iii.on(CHANGED, bucket ? { filters: { 'input.bucket': { $eq: bucket } } } : {}, () => void read())
    onCleanup(off)
    // An older worker has no such function to observe: the read says so itself.
    void off.ready.then(
      () => read(),
      () => read(),
    )
  })

  return {
    files,
    buckets,
    loading,
    older,
    failure,
    waiting: () => {
      const all = held()
      if (!all) return 0
      const known = new Set(files().map(idOf))
      return all.filter((f) => !known.has(idOf(f))).length
    },
    more: () => void more(),
    again: () => read(true),
    show: () => {
      const all = held()
      if (!all) return
      next = nextHeld
      batch(() => {
        setHeld(null)
        setFiles(all)
      })
    },
    hold: (now) => {
      still = now
    },
  }
}

const [buckets, setBuckets] = createSignal<readonly Bucket[] | null>(null)
const [bucketsFailed, setBucketsFailed] = createSignal<Failure | null>(null)

export { buckets, bucketsFailed }

export async function readBuckets(): Promise<void> {
  try {
    const answer = await storage.buckets()
    batch(() => {
      setBuckets(answer.buckets)
      setBucketsFailed(null)
    })
  } catch (why) {
    setBucketsFailed(failureOf(why))
  }
}

export const bucketOf = (name: string) => buckets()?.find((b) => b.name === name)

const SERVICE: Record<Bucket['provider'], string> = {
  local: 'This engine’s disk',
  s3: 'Amazon S3',
  r2: 'Cloudflare R2',
  gcs: 'Google Cloud Storage',
  worker: 'Another worker',
  unknown: 'Unknown service',
}

export function serviceOf(b: Bucket): string {
  if (b.provider === 'worker' && b.worker) return `Served by ${b.worker}`
  return b.provider === 's3' && b.endpoint_url ? 'S3-compatible' : SERVICE[b.provider]
}
