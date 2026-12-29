import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react'
import { stageLabel } from './configuration/bucket'
import { bucketUnavailable, errorCode, errorText } from './lib/errors'
import { type BucketSummary, bucketProviderLabel, parseBucketList } from './lib/objects'

const LIST_LIMIT = 250

interface Listing {
  objects: { key: string; size: number; last_modified: string }[]
  common_prefixes: string[]
}

interface Page extends Listing {
  next_cursor?: string | null
}

export function bucketRow(bucket: BucketSummary) {
  return { name: bucket.name, label: bucketProviderLabel(bucket), display: bucket.display }
}

type BucketRow = ReturnType<typeof bucketRow>

export function useBuckets(host: Host) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, '')
  const details = useRef(new WeakMap<BucketRow[], Map<string, BucketSummary>>())
  useEffect(() => {
    return () => {
      details.current = new WeakMap()
    }
  }, [])
  const read = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::storage-ui::buckets::${id}`,
    sources: [],
    remember: ['storage::listBuckets'],
    fetch: async () => {
      try {
        const visit = details.current
        const buckets = parseBucketList(await host.iii.call('storage::listBuckets', {}))
        const rows = buckets.map(bucketRow)
        const current = new Map<string, BucketSummary>()
        for (const { name, provider, direct_downloads, error, error_stage } of buckets) {
          current.set(name, { name, provider, direct_downloads, error, error_stage })
        }
        visit.set(rows, current)
        return rows
      } catch (error) {
        throw Object.assign(new Error(errorText(error)), { code: errorCode(error) })
      }
    },
  })
  const current = read.fresh && read.data ? details.current.get(read.data) : undefined
  return { ...read, current }
}

const UNAVAILABLE = 'Bucket unavailable\n'

export function useFolder(host: Host, bucket: string | null, prefix: string) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, '')
  // Continuation tokens belong to this visit only, never to the remembered rows.
  const cursors = useRef(new WeakMap<Listing, string>())
  const request = useMemo(() => ({ bucket, prefix, delimiter: '/', limit: LIST_LIMIT }), [bucket, prefix])
  const read = useCallback(async (cursor?: string) => {
    const response = await host.iii.call<Page>('storage::listObjects', { ...request, ...(cursor ? { cursor } : {}) })
    const rows = {
      objects: response.objects.map(({ key, size, last_modified }) => ({ key, size, last_modified })),
      common_prefixes: response.common_prefixes,
    }
    if (response.next_cursor) cursors.current.set(rows, response.next_cursor)
    return rows
  }, [host, request])
  const first = useWorkerLive({
    iii: host.iii,
    handlerId: `iii::storage-ui::objects::${id}`,
    sources: [],
    remember: ['storage::listObjects', request],
    fetch: async () => {
      if (!bucket) return null
      try {
        return await read()
      } catch (error) {
        const unavailable = bucketUnavailable(error)
        const text = unavailable
          ? UNAVAILABLE + [stageLabel(unavailable.stage), unavailable.message].filter(Boolean).join(' · ')
          : errorText(error)
        throw Object.assign(new Error(text), { code: errorCode(error) })
      }
    },
  })

  const [more, setMore] = useState<{
    base: Listing
    rows: Listing
    pages: number
    error?: string
  } | null>(null)
  const [range, setRange] = useState({ bucket, prefix, pages: 1 })
  if (range.bucket !== bucket || range.prefix !== prefix) {
    setRange({ bucket, prefix, pages: 1 })
    setMore(null)
  }
  const base = first.data
  if (!base && more) setMore(null)
  const current = more?.base === base ? more : null
  const shown = current?.rows ?? base
  const pages = current?.pages ?? 1
  const cursor = shown && cursors.current.get(shown)
  const loadingMore = Boolean(cursor && pages < range.pages && !current?.error)

  // After a refresh, follow the new cursors to the same depth.
  useEffect(() => {
    if (!first.fresh || !base || !shown || !cursor || !loadingMore) return
    let active = true
    const append = async (initial: Listing, start: Listing, token: string) => {
      const rows = { objects: [...start.objects], common_prefixes: [...start.common_prefixes] }
      let next: string | undefined = token
      let count = pages
      while (next && count < range.pages) {
        const page = await read(next)
        if (!active) return
        rows.objects.push(...page.objects)
        rows.common_prefixes.push(...page.common_prefixes)
        next = cursors.current.get(page)
        count++
      }
      if (next) cursors.current.set(rows, next)
      setMore({ base: initial, rows, pages: count })
    }
    void append(base, shown, cursor).catch((error: unknown) => {
      if (active) setMore({ base, rows: shown, pages, error: errorText(error) })
    })
    return () => {
      active = false
    }
  }, [base, cursor, first.fresh, loadingMore, pages, range.pages, read, shown])

  const restoring = loadingMore && more && more.base !== base
  const message = first.error ?? current?.error
  return {
    listing: restoring && more ? more.rows : shown,
    error: message?.startsWith(UNAVAILABLE)
      ? { headline: 'Bucket unavailable', detail: message.slice(UNAVAILABLE.length) }
      : message && { headline: undefined, detail: message },
    fresh: first.fresh && Boolean(shown) && !restoring && !current?.error,
    canLoadMore: first.fresh && !loadingMore,
    refresh: first.refresh,
    hasMore: Boolean(cursor),
    loadMore: () => {
      if (!first.fresh || !cursor || loadingMore) return
      setRange({ bucket, prefix, pages: Math.max(range.pages, pages + 1) })
      if (current?.error) setMore({ ...current, error: undefined })
    },
    loadingMore,
  }
}
