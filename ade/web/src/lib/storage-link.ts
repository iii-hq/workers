/**
 * `iii://storage/<bucket>/<key>`: the engine-wide reference to a storage
 * object. The storage worker hands it out as `uri` (listObjects, headObject,
 * putObject, getObject) and its descriptions tell the agent to show the
 * person that, not a presigned URL. A reply's link or inline code naming one
 * opens the object here instead of being dropped as an unknown scheme.
 *
 * Read the way the apps read it (Android `StorageLink.parse`): the scheme in
 * any case, the host exactly `storage`; the bucket and the key each
 * percent-decoded as UTF-8 (`+` stays `+`); no empty bucket, no `.` or `..`
 * segment, no empty segment but a folder's last, no control character.
 * `iii://storage/<bucket>` is the bucket's root and a key ending in `/` a
 * folder. Unlike the apps, a raw `?` or `#` names nothing: the storage worker
 * writes them `%3F` and `%23` in a key, so one here comes from a reference it
 * did not hand out, and cutting there would open another object.
 */

import { errorCode, errorMessage } from '@iii-dev/console-ui/format'
import { isFunctionNotFound } from '@/lib/errors'
import { getIiiClient } from '@/lib/iii-client'
import { requestPanelOpen } from '@/lib/panel-context'
import { getExtPage, getWorkerPagesOff, WORKER_PAGES_OFF } from '@/lib/ui-slots'

export interface StorageLink {
  /** The bucket's name in the storage worker's configuration. */
  bucket: string
  /** Decoded; `''` for the bucket's root, ending in `/` for a folder. */
  key: string
}

/** The storage worker's console page (`storage/ui/page.tsx`). */
export const STORAGE_PAGE_ID = 'storage-manager'

/** Seconds a link opened in a new tab stays valid, as the Storage page's download. */
const PRESIGN_TTL_SECONDS = 600

const SCHEME = 'iii://'
const HOST = 'storage'

/** U+0000–U+001F and U+007F–U+009F, as Java's `isISOControl`. */
function hasControl(text: string): boolean {
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i)
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) return true
  }
  return false
}

function decode(text: string): string | null {
  try {
    return decodeURIComponent(text)
  } catch {
    return null
  }
}

/** The item an `iii://storage/…` link names, or null when it names none. */
export function parseStorageLink(url: string): StorageLink | null {
  if (url.slice(0, SCHEME.length).toLowerCase() !== SCHEME) return null
  const rest = url.slice(SCHEME.length)
  if (/[?#]/.test(rest)) return null
  const slash = rest.indexOf('/')
  if (slash < 0 || rest.slice(0, slash) !== HOST) return null
  const path = rest.slice(slash + 1)
  const split = path.indexOf('/')
  const bucket = decode(split < 0 ? path : path.slice(0, split))
  const key = decode(split < 0 ? '' : path.slice(split + 1))
  if (bucket === null || key === null) return null
  if (
    bucket === '' ||
    bucket === '.' ||
    bucket === '..' ||
    bucket.includes('/')
  )
    return null
  if (hasControl(bucket) || hasControl(key)) return null
  if (key !== '') {
    const segments = key.split('/')
    if (key.endsWith('/')) segments.pop()
    if (segments.some((s) => s === '' || s === '.' || s === '..')) return null
  }
  return { bucket, key }
}

/** The bucket's root or a folder, rather than an object. */
export function isStorageFolder(link: StorageLink): boolean {
  return link.key === '' || link.key.endsWith('/')
}

/** The folder that holds the item, `''` for the bucket's root; a folder is its own. */
export function storageLinkFolder(link: StorageLink): string {
  if (isStorageFolder(link)) return link.key
  const slash = link.key.lastIndexOf('/')
  return slash < 0 ? '' : link.key.slice(0, slash + 1)
}

/** How the person reads the item: `bucket/key`. */
export function storageLinkLabel(link: StorageLink): string {
  return link.key ? `${link.bucket}/${link.key}` : link.bucket
}

/** The storage worker's own error code (`OBJECT_NOT_FOUND`, …), which rides
    inside the transport's `handler error: {json}` message without a text. */
function storageCode(err: unknown): string | undefined {
  const own = errorMessage(err).match(/"code"\s*:\s*"([A-Z][A-Z0-9_]*)"/)?.[1]
  return own ?? errorCode(err)
}

/** A failure already worded for the person. */
class StorageLinkError extends Error {}

/** One readable sentence for a call about `link` that failed. */
export function storageLinkError(link: StorageLink, err: unknown): string {
  const label = storageLinkLabel(link)
  if (isFunctionNotFound(err)) {
    return 'Storage is not available. Enable or reconnect the storage worker, then click this link again.'
  }
  switch (storageCode(err)) {
    case 'OBJECT_NOT_FOUND':
      return `${label} is not in storage: it was moved or deleted.`
    case 'UNKNOWN_BUCKET':
      return `This engine's storage has no bucket named ${link.bucket}.`
    case 'BUCKET_UNAVAILABLE':
      return `The bucket ${link.bucket} is unavailable. Check it in Storage's configuration.`
    default:
      return `Could not open ${label}: ${errorMessage(err)}`
  }
}

/**
 * Open what a storage link names, the way the console opens storage objects
 * elsewhere (the command palette's storage source): the Storage page at
 * that bucket, folder and object. The item is checked first, so a link to
 * something gone says so here instead of opening the page somewhere else.
 * Without the Storage page (an older storage worker, or its page not loaded)
 * an object opens in a new tab through `storage::presignUrl`.
 *
 * Call it from the click itself: the new tab is opened before anything is
 * awaited, or the browser blocks it; a blocked tab is said, not retried.
 * Rejects with a readable `Error`.
 */
export async function openStorageLink(link: StorageLink): Promise<void> {
  const page = getExtPage(STORAGE_PAGE_ID) !== undefined
  const folder = isStorageFolder(link)
  if (!page && folder) {
    throw new StorageLinkError(
      `${storageLinkLabel(link)} is a folder, and the Storage page is not available. ${
        getWorkerPagesOff()
          ? `${WORKER_PAGES_OFF.title}. ${WORKER_PAGES_OFF.description}`
          : 'Enable or reconnect the storage worker, then click this link again.'
      }`,
    )
  }
  const tab = page ? null : window.open('', '_blank')
  if (!page && !tab) {
    throw new StorageLinkError(
      `The browser blocked the new tab for ${storageLinkLabel(link)}. Allow pop-ups for this page, then click the link again.`,
    )
  }
  try {
    const client = await getIiiClient()
    if (page) {
      if (folder) {
        await client.call('storage::listObjects', {
          bucket: link.bucket,
          prefix: link.key,
          delimiter: '/',
          limit: 1,
        })
      } else {
        await client.call('storage::headObject', {
          bucket: link.bucket,
          key: link.key,
        })
      }
      requestPanelOpen({
        pageId: STORAGE_PAGE_ID,
        context: {
          bucket: link.bucket,
          prefix: storageLinkFolder(link),
          ...(folder ? {} : { objectKey: link.key }),
        },
      })
      return
    }
    const signed = await client.call<{ url?: unknown }>('storage::presignUrl', {
      bucket: link.bucket,
      key: link.key,
      method: 'GET',
      expires_in_seconds: PRESIGN_TTL_SECONDS,
    })
    const url = typeof signed?.url === 'string' ? signed.url : ''
    if (!/^https?:\/\//i.test(url)) {
      throw new StorageLinkError(
        `Storage answered without a link for ${storageLinkLabel(link)}.`,
      )
    }
    if (tab) {
      tab.opener = null
      tab.location.href = url
    }
  } catch (err) {
    tab?.close()
    if (err instanceof StorageLinkError) throw err
    throw new StorageLinkError(storageLinkError(link, err))
  }
}
