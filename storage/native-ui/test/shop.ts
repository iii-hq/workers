/** A made-up engine for the pages: a few buckets, their files, and every function a page asks for. */
import { createTestHost, type Env, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { inject } from 'vitest'
import type { Bucket, Latest, LatestBucket } from '../src/api'

export const NOW = Date.parse('2026-12-30T20:00:00Z')

/** `minutes` ago. */
export const file = (bucket: string, key: string, minutes: number, more: Partial<Latest> = {}): Latest => ({
  bucket,
  key,
  size: 48_211,
  etag: `"${bucket}-${key}"`,
  last_modified: new Date(NOW - minutes * 60_000).toISOString(),
  ...more,
})

export const bucket = (name: string, more: Partial<Bucket> = {}): Bucket => ({
  name,
  bucket: name,
  provider: 'local',
  read_only: false,
  direct_downloads: true,
  ...more,
})

export const KEYS = 'postcards/kyoto.png notes.md clips/ferry.mp4 plan.pdf orders.csv logo.fig'.split(' ')

export const WIDE: Partial<Env> = { windowClass: 'wide', platform: 'macos', width: 1206, height: 860 }
export const NARROW: Partial<Env> = { windowClass: 'compact', platform: 'ios', width: 402, height: 780 }

export interface Shop {
  files: Latest[]
  buckets: Bucket[]
  known: Partial<LatestBucket>[]
  /** What was asked, as "function payload". */
  asked: { fn: string; ask: Record<string, unknown> }[]
  /** A function that fails: its worker's words, as it says them. */
  fails: Record<string, { code: string; message?: string; stage?: string }>
  /** Buckets whose service refuses to list them. */
  lost: string[]
  /** Until then no answer of a search comes from that bucket. */
  slow?: Record<string, Promise<void>>
  /** Until then no answer comes. */
  after?: Promise<void>
  /** For a page of a folder after its first: what it waits for. */
  later?: (cursor: number) => Promise<void> | undefined
  /** Until then what a file is, by its key, isn't answered. */
  heads?: Record<string, Promise<void>>
  /** Until then no bytes of a file come. */
  gate?: Promise<void>
}

/** A part of a text, as the worker's own (src/handlers/read_for_message.rs). */
const text = (s: string, { offset, length }: { offset: number; length: number }) => {
  const all = Buffer.from(s)
  return { data: all.subarray(offset, offset + length).toString('base64'), size: all.length, mime: 'text/plain' }
}

export async function shop(given: Partial<Shop> = {}, options: Partial<TestHostOptions> = {}) {
  const s: Shop = {
    files: KEYS.map((key, i) => file(i % 2 ? 'reports' : 'acme-media', key, i * 7 + 2)),
    buckets: [bucket('acme-media'), bucket('reports')],
    known: [],
    asked: [],
    fails: {},
    lost: [],
    ...given,
  }
  const answers: Record<string, (ask: any) => unknown> = {
    listBuckets: () => ({ buckets: s.buckets, count: s.buckets.length, config_id: 'storage' }),
    latestObjects: ({ buckets, before, limit = 60, per_bucket }: any) => {
      const mine = s.files.filter((f) => !buckets || buckets.includes(f.bucket))
      const all = per_bucket
        ? mine.filter((f) => mine.filter((o) => o.bucket === f.bucket).indexOf(f) < per_bucket)
        : mine
      const at = Number(before ?? 0)
      return {
        objects: all.slice(at, at + limit),
        next_cursor: at + limit < all.length ? String(at + limit) : null,
        buckets: s.buckets
          .filter((b) => !buckets || buckets.includes(b.name))
          .map((b) => {
            const own = s.files.filter((f) => f.bucket === b.name)
            const folders = [...new Set(own.filter((f) => f.key.includes('/')).map((f) => `${f.key.split('/')[0]}/`))]
            return {
              bucket: b.name,
              state: 'ready',
              all: true,
              files: own.length,
              ...(own[0] ? { latest_at: own[0].last_modified } : {}),
              folders: folders.map((prefix) => ({
                prefix,
                files: own.filter((f) => f.key.startsWith(prefix)).length,
                latest_at: own[0].last_modified,
              })),
              ...s.known.find((k) => k.bucket === b.name),
            }
          }),
      }
    },
    listObjects: async ({ bucket, prefix, cursor, limit }: any) => {
      await s.later?.(Number(cursor ?? 0))
      const inside = s.files
        .filter((f) => f.bucket === bucket && f.key.startsWith(prefix))
        .sort((a, b) => (a.key < b.key ? -1 : 1))
      const objects = inside.filter((f) => !f.key.slice(prefix.length).includes('/'))
      const at = Number(cursor ?? 0)
      return {
        objects: objects.slice(at, at + limit).map(({ bucket: _, ...o }) => o),
        common_prefixes: at
          ? []
          : [
              ...new Set(
                inside
                  .filter((f) => f.key.slice(prefix.length).includes('/'))
                  .map((f) => `${prefix}${f.key.slice(prefix.length).split('/')[0]}/`),
              ),
            ],
        next_cursor: at + limit < objects.length ? String(at + limit) : null,
      }
    },
    // As the worker: a thousand files a call, the words anywhere in the path and one in the name.
    findObjects: async ({ bucket, text, cursor }: any) => {
      await s.slow?.[bucket]
      if (s.lost.includes(bucket)) {
        throw new HostError('invocation_failed', 'handler error: {"code":"PROVIDER_AUTH_FAILED","message":"no"}')
      }
      const all = s.files.filter((f) => f.bucket === bucket)
      const at = Number(cursor ?? 0)
      const words = text.toLowerCase().split(' ')
      const has = (key: string) =>
        words.every((w: string) => key.toLowerCase().includes(w)) &&
        words.some((w: string) => key.toLowerCase().split('/').pop()?.includes(w))
      const part = all.slice(at, at + 1000)
      const folders = [...new Set(part.map((f) => f.key.split('/').slice(0, -1).join('/')).filter((p) => p && has(p)))]
      return {
        objects: part.filter((f) => has(f.key)).map(({ bucket: _, ...o }) => o),
        folders: folders.map((p) => `${p}/`).filter((p) => p.split('/').length <= 65),
        deeper: folders.some((p) => p.split('/').length > 64),
        looked: part.length,
        next_cursor: at + 1000 < all.length ? String(at + 1000) : null,
      }
    },
    headObject: async ({ bucket, key }: any) => {
      const is = s.files.find((f) => f.bucket === bucket && f.key === key)
      await s.heads?.[key]
      return is
    },
    readForMessage: async (ask: any) => {
      await s.gate
      return text('# Quay\n\nThe market opens on Tuesday.\n', ask)
    },
    moveObject: () => ({ source_deleted: true }),
    getBucket: ({ name }: any) => ({
      name,
      bucket: {
        provider: 'r2',
        account_id: 'acme',
        secret_access_key: '__redacted__',
        access_key_id: 'secret://ACME_R2',
        bucket: 'media',
      },
    }),
    saveBucket: ({ name }: any) => ({ name, saved: true }),
    testBucket: () => ({ ok: true, provider: 'local', latency_ms: 12 }),
  }
  answers.copyObject = ({ source_key, bucket, key }: any) => {
    const has = (k: string) => s.files.find((f) => f.bucket === bucket && f.key === k)
    if (has(key)) {
      throw new HostError('invocation_failed', 'handler error: {"code":"OBJECT_EXISTS","message":"it is there"}')
    }
    const from = has(source_key)
    if (from) s.files.push({ ...from, key })
    return {}
  }
  answers.deleteObject = ({ bucket, key }: any) => {
    s.files = s.files.filter((f) => f.bucket !== bucket || f.key !== key)
    return {}
  }
  for (const fn of 'putObject deleteBucket'.split(' ')) answers[fn] = () => ({})
  const host = await createTestHost({
    bundle: inject('screens'),
    ns: 'storage',
    now: NOW,
    calls: Object.fromEntries(
      Object.entries(answers).map(([fn, answer]) => [
        `storage::${fn}`,
        (ask: unknown) => {
          s.asked.push({ fn, ask: (ask ?? {}) as Record<string, unknown> })
          const failure = s.fails[fn]
          if (failure) throw new HostError('invocation_failed', `handler error: ${JSON.stringify(failure)}`)
          return s.after ? s.after.then(() => answer(ask ?? {})) : answer(ask ?? {})
        },
      ]),
    ),
    ...options,
    // A folder opens as a list: the columns have their own tests.
    storage: { folders: 'list', ...options.storage },
    env: { ...WIDE, ...options.env },
  })
  return { h: host, s }
}

/** The files of the wall in the order they are sent, by their keys in their buckets. */
export const names = (h: TestHost) => (h.items('wall') as unknown as { name: string }[]).map((p) => p.name)
