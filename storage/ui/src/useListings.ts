import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useEffect, useId, useRef, useState } from 'react'
import { stageLabel } from './configuration/bucket'
import { bucketUnavailable, errorCode, errorText } from './lib/errors'
import { bucketProviderLabel, parseBucketList } from './lib/objects'

const LIST_LIMIT = 250

interface Listing {
  objects: { key: string; size: number; last_modified: string }[]
  common_prefixes: string[]
}

interface Page extends Listing {
  next_cursor?: string | null
}

export function useBuckets(host: Host) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, '')
  return useWorkerLive({
    iii: host.iii,
    handlerId: `iii::storage-ui::buckets::${id}`,
    sources: [],
    remember: ['storage::listBuckets'],
    fetch: async () => {
      try {
        const buckets = parseBucketList(await host.iii.call('storage::listBuckets', {}))
        // The label needs to know if there is a custom endpoint. Keep no URL.
        return buckets.map((bucket) => ({
          name: bucket.name,
          provider: bucket.provider,
          label: bucketProviderLabel(bucket),
          display: bucket.display,
          direct_downloads: bucket.direct_downloads,
          error: bucket.error,
          error_stage: bucket.error_stage,
        }))
      } catch (error) {
        throw Object.assign(new Error(errorText(error)), { code: errorCode(error) })
      }
    },
  })
}

const UNAVAILABLE = 'Bucket unavailable\n'

export function useFolder(host: Host, bucket: string | null, prefix: string) {
  const id = useId().replace(/[^a-zA-Z0-9]/g, '')
  // Continuation tokens belong to this visit only, never to the remembered rows.
  const cursors = useRef(new WeakMap<Listing, string>())
  const request = { bucket, prefix, delimiter: '/', limit: LIST_LIMIT }
  const read = async (cursor?: string) => {
    const response = await host.iii.call<Page>('storage::listObjects', { ...request, ...(cursor ? { cursor } : {}) })
    const rows = {
      objects: response.objects.map(({ key, size, last_modified }) => ({ key, size, last_modified })),
      common_prefixes: response.common_prefixes,
    }
    if (response.next_cursor) cursors.current.set(rows, response.next_cursor)
    return rows
  }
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

  const [more, setMore] = useState<{ base: Listing; rows: Listing } | null>(null)
  const [loadingMore, setLoadingMore] = useState(false)
  const [moreError, setMoreError] = useState<string | null>(null)
  const generation = useRef(0)
  useEffect(() => {
    setLoadingMore(false)
    setMoreError(null)
    return () => {
      generation.current++
    }
  }, [first.data, bucket, prefix])
  const listing = more && more.base === first.data ? more.rows : first.data
  const cursor = listing && cursors.current.get(listing)
  const loadMore = async () => {
    if (!first.fresh || !first.data || !cursor || !listing || loadingMore) return
    const current = generation.current
    setLoadingMore(true)
    setMoreError(null)
    try {
      const page = await read(cursor)
      if (current !== generation.current) return
      const rows = {
        objects: [...listing.objects, ...page.objects],
        common_prefixes: [...listing.common_prefixes, ...page.common_prefixes],
      }
      const next = cursors.current.get(page)
      if (next) cursors.current.set(rows, next)
      setMore({ base: first.data, rows })
    } catch (error) {
      if (current === generation.current) setMoreError(errorText(error))
    } finally {
      if (current === generation.current) setLoadingMore(false)
    }
  }
  const message = first.error ?? moreError
  return {
    listing,
    error: message?.startsWith(UNAVAILABLE)
      ? { headline: 'Bucket unavailable', detail: message.slice(UNAVAILABLE.length) }
      : message && { headline: undefined, detail: message },
    fresh: first.fresh && Boolean(listing),
    refresh: first.refresh,
    hasMore: Boolean(cursor),
    loadMore,
    loadingMore,
  }
}
