/** Links as people paste them, and what they lead to. */

import type { Bookmark } from './api'

export const MOST_BOOKMARKS = 20

/** The link in what was typed or pasted, with `https://` where only the rest was. Null when it is none. */
export function asLink(typed: string): string | null {
  const text = typed.trim()
  if (!text || /\s/.test(text) || text.length > 2048) return null
  const full = /^[a-z][a-z0-9+.-]*:/i.test(text) && !/^[^/]*:\d+(\/|$)/.test(text) ? text : `https://${text}`
  if (/^iii:\/\/[^/]/i.test(full)) return full
  if (!URL.canParse(full)) return null
  const { protocol, hostname } = new URL(full)
  if (protocol !== 'http:' && protocol !== 'https:') return null
  // "plan" alone is a word, unless it was written as an address.
  return hostname.includes('.') || hostname === 'localhost' || full === text ? full : null
}

/** What names a link without a title: "docs.example.com". */
export function hostOfLink(url: string): string {
  if (/^iii:/i.test(url)) return url
  return URL.canParse(url) ? new URL(url).host : url
}

/** A place in this chat. */
export interface PlaceInChat {
  conversation: string
  message?: string
  thread?: string
}

/** Where a link to a conversation or a message leads. The address before the `#` is that of somebody's own machine. */
export function placeOf(url: string): PlaceInChat | null {
  if (!URL.canParse(url)) return null
  const [page, query] = new URL(url).hash.split('?')
  if (page !== '#/worker/chat-client/chat-client' || !query) return null
  try {
    const context: unknown = JSON.parse(new URLSearchParams(query).get('context') ?? 'null')
    const { conversation, message, thread } = (context ?? {}) as Record<string, unknown>
    if (typeof conversation !== 'string') return null
    return {
      conversation,
      ...(typeof message === 'string' ? { message } : {}),
      ...(typeof thread === 'string' ? { thread } : {}),
    }
  } catch {
    return null
  }
}

/** The file or folder that an `iii://storage/…` link names, as the page of Storage takes it. */
export function storedAt(url: string): { bucket: string; prefix: string; objectKey?: string } | null {
  const [, bucket, key = ''] = /^iii:\/\/storage\/([^/]+)(?:\/(.*))?$/i.exec(url) ?? []
  if (!bucket) return null
  try {
    const path = decodeURIComponent(key)
    const prefix = path.slice(0, path.lastIndexOf('/') + 1)
    return { bucket: decodeURIComponent(bucket), prefix, ...(path === prefix ? {} : { objectKey: path }) }
  } catch {
    return null
  }
}

/** The list with one more, or with another in the place of one: at the end when that one is gone meanwhile. */
export function withBookmark(list: readonly Bookmark[], before: Bookmark | null, item: Bookmark): Bookmark[] {
  const at = before ? list.findIndex((b) => b.url === before.url && b.title === before.title) : -1
  return at < 0 ? [...list, item] : list.map((b, i) => (i === at ? item : b))
}
