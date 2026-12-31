/** What the pages ask of the worker (src/handlers/*.rs), and what a failure of it says. */
import { type HostFile, IiiError, iii, type JsonObject } from '@iii-dev/native-ui'

export interface Stored {
  bucket: string
  key: string
  size: number
  etag: string
  last_modified: string
  content_type?: string | null
  uri?: string
}

/** A file of the wall; `rest`: it stands for older ones of its folder too. */
export interface Latest extends Stored {
  rest?: { prefix: string; files: number }
}

export interface Failure {
  code: string
  message: string
  stage?: string
}

export interface LatestBucket {
  bucket: string
  state: 'ready' | 'reading' | 'failed'
  files?: number
  all?: boolean
  latest_at?: string
  folders?: { prefix: string; files: number; latest_at: string }[]
  error?: Failure
}

export interface LatestAnswer {
  objects: Latest[]
  buckets: LatestBucket[]
  next_cursor: string | null
}

export interface Bucket {
  name: string
  provider: 's3' | 'r2' | 'gcs' | 'local' | 'worker' | 'unknown'
  bucket: string
  endpoint_url?: string
  worker?: string
  display?: { icon?: string; color?: string }
  read_only: boolean
  direct_downloads: boolean
  error?: string
  error_stage?: string
}

export interface Listed {
  objects: Omit<Stored, 'bucket'>[]
  common_prefixes: string[]
  next_cursor: string | null
}

/** What one call of a search found, and where the next one goes on; null at the end of the bucket. */
export interface Found {
  objects: Omit<Stored, 'bucket'>[]
  folders: string[]
  /** A folder more than 64 folders deep has the words: the worker names none of those. */
  deeper?: boolean
  looked: number
  next_cursor: string | null
}

const call = <T>(fn: string, payload: object = {}, timeoutMs?: number) =>
  iii.call<T>(`storage::${fn}`, payload as JsonObject, timeoutMs ? { timeoutMs } : undefined)

export const storage = {
  latest: (ask: { buckets?: string[]; limit?: number; per_bucket?: number; before?: string; refresh?: boolean }) =>
    call<LatestAnswer>('latestObjects', ask),
  buckets: () => call<{ buckets: Bucket[] }>('listBuckets'),
  list: (bucket: string, prefix: string, cursor: string | null) =>
    call<Listed>('listObjects', { bucket, prefix, delimiter: '/', limit: 1000, ...(cursor ? { cursor } : {}) }),
  find: (bucket: string, text: string, cursor: string | null) =>
    call<Found>('findObjects', { bucket, text, ...(cursor ? { cursor } : {}) }),
  head: (bucket: string, key: string) =>
    call<{ size: number; etag: string; last_modified: string; content_type: string; uri?: string }>('headObject', {
      bucket,
      key,
    }),
  read: (bucket: string, key: string, offset: number, length: number) =>
    call<{ data: string; size: number; mime: string }>('readForMessage', { bucket, key, offset, length }),
  link: (bucket: string, key: string) =>
    call<{ url: string; expires_at: string }>('presignUrl', { bucket, key, method: 'GET', expires_in_seconds: 86_400 }),
  /** Never over a file that is there: `OBJECT_EXISTS`. */
  move: (bucket: string, source_key: string, key: string) =>
    call<{ source_deleted: boolean }>('moveObject', { bucket, source_key, key, if_none_match: '*' }, 120_000),
  copy: (bucket: string, source_key: string, key: string) =>
    call('copyObject', { source_bucket: bucket, source_key, bucket, key, if_none_match: '*' }, 120_000),
  remove: (bucket: string, key: string) => call('deleteObject', { bucket, key }),
  newFolder: (bucket: string, key: string) => call('putObject', { bucket, key, body_base64: '', if_none_match: '*' }),
  bucket: (name: string) => call<{ name: string; bucket: JsonObject }>('getBucket', { name }),
  save: (ask: { name: string; previous_name?: string; bucket: JsonObject; create_bucket?: boolean }) =>
    call<{ name: string; error?: string; created_bucket?: boolean }>('saveBucket', ask, 60_000),
  test: (bucket: JsonObject, name?: string) =>
    call<{ ok: boolean; latency_ms: number; message?: string; stage?: string; bucket_missing?: boolean }>(
      'testBucket',
      { bucket, ...(name ? { name } : {}) },
      35_000,
    ),
  forget: (name: string) => call<{ deleted: boolean }>('deleteBucket', { name }),
}

export const CHANGED = 'storage::on-latest-changed'

/** A picture as the host reads it: a light copy where the worker makes one, kept under the file's version. */
export const picture = (f: Stored, edge: 320 | 640 | 1280): HostFile => ({
  fn: 'storage::readForMessage',
  payload: { bucket: f.bucket, key: f.key, etag: f.etag, edge },
  key: f.etag,
})

/** The file itself. */
export const whole = (f: Pick<Stored, 'bucket' | 'key'> & { etag?: string }): HostFile => ({
  fn: 'storage::readForMessage',
  payload: { bucket: f.bucket, key: f.key, ...(f.etag ? { etag: f.etag } : {}) },
  ...(f.etag ? { key: f.etag } : {}),
})

/** The worker's code and words: its failures are JSON in the message. */
export function failureOf(why: unknown): Failure {
  const code = why instanceof IiiError ? why.code : ''
  const said = why instanceof Error ? why.message : String(why)
  const at = said.indexOf('{')
  if (at >= 0) {
    try {
      const v = JSON.parse(said.slice(at)) as Record<string, unknown>
      if (typeof v.code === 'string') {
        return {
          code: v.code,
          message: typeof v.message === 'string' ? v.message : said.slice(0, at).trim() || v.code,
          ...(typeof v.stage === 'string' ? { stage: v.stage } : {}),
        }
      }
    } catch {
      // Not the worker's: the words as they are.
    }
  }
  return { code, message: said.replace(/^(Error|IiiError):\s*/, '') || 'Something went wrong' }
}

/** The function isn't on this engine: an older worker, or none. */
export const missing = (f: Failure) =>
  f.code === 'function_not_found' || /not[ _]found.*function|function.*not[ _]found/i.test(f.message)
