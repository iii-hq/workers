/** Links as people paste them, and what they lead to. */

import type { Bookmark } from './api'

export const MOST_BOOKMARKS = 20

/** A web address, its host apart. The scripts of the iii app have no `URL`, and they use this file, too. */
const WEB = /^https?:\/\/(?:[^/\\?#@\s]*@)?((?:[^/\\?#@:\s]+|\[[\da-f:.]+\])(?::\d+)?)(?:[/\\?#]\S*)?$/i

/** The link in what was typed or pasted, with `https://` where only the rest was. Null when it is none. */
export function asLink(typed: string): string | null {
  const text = typed.trim()
  if (!text || /\s/.test(text) || text.length > 2048) return null
  const full = /^[a-z][a-z0-9+.-]*:/i.test(text) && !/^[^/]*:\d+(\/|$)/.test(text) ? text : `https://${text}`
  if (/^iii:\/\/[^/]/i.test(full)) return full
  const host = WEB.exec(full)?.[1].replace(/:\d+$/, '')
  // "plan" alone is a word, unless it was written as an address.
  return host && (host.includes('.') || host === 'localhost' || full === text) ? full : null
}

/** What names a link without a title: "docs.example.com". */
export const hostOfLink = (url: string): string => WEB.exec(url)?.[1].toLowerCase() ?? url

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

/* links to a message or a conversation of the chat, as `message::link` makes them (src/links.rs) */

export interface LinkTo {
  conversation?: string
  message?: string
  /** The message it answers, when only its thread has it. */
  thread?: string
}

/** Wherever the console runs: it is opened here, and nothing goes to that address. */
const PAGE = /^https?:\/\/[^\s#]+#\/worker\/chat-client\/chat-client\?context=([^\s&#]+)$/
/** The same of a message, as a quote has it: short, for it stands in the field where somebody writes. */
const SHORT = /^iii:\/\/chat\/([\w-]{1,80})$/i
const ID = /^[\w-]{1,80}$/

/** Where it leads, who wrote it and when, each once: a conversation with one person is called like them. */
export const wordsOf = (...parts: (string | null | undefined)[]): string =>
  [...new Set(parts)].filter(Boolean).join(', ')

/** What a link asks for. Somebody else wrote it: only ids are taken from it. */
export function linkTo(context: unknown): LinkTo | null {
  if (!context || typeof context !== 'object') return null
  const to: LinkTo = {}
  for (const key of ['conversation', 'message', 'thread'] as const) {
    const id = (context as Record<string, unknown>)[key]
    if (typeof id === 'string' && ID.test(id)) to[key] = id
  }
  return to.message || to.conversation ? to : null
}

/** The address of the page alone, once what a link asked for is open. Null: it asks for nothing, or is another page's. */
export const pageAlone = (hash: string): string | null =>
  /^(#\/worker\/chat-client\/chat-client)\?context=[^&]*$/.exec(hash)?.[1] ?? null

/** Where a link leads, or null when it is one of the web. */
export function readLink(href: string): LinkTo | null {
  const message = SHORT.exec(href)?.[1]
  if (message) return { message }
  const context = PAGE.exec(href)?.[1]
  if (!context) return null
  try {
    return linkTo(JSON.parse(decodeURIComponent(context)))
  } catch {
    return null
  }
}
