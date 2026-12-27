import { useSyncExternalStore } from 'react'

/**
 * What another app on the phone shared into the installed console. The
 * manifest names `./share` as the place; the service worker (`public/sw.js`)
 * answers that request, keeps the share in a cache of its own and opens the
 * console, which lists it above the message box.
 *
 * A share stays in that cache until a message with it was sent or somebody
 * discards it, so neither a reload nor the next share loses it. It never
 * touches a draft by itself: any web page can send a form there too.
 */
export interface SharedIn {
  id: string
  text: string
  files: { name: string; type: string }[]
  /** The chat whose draft it was added to, on this page. */
  addedTo?: string
}

/** One share as `public/sw.js` writes it; its files lie beside it. */
interface SharedInEntry {
  title: string
  text: string
  url: string
  files: { name: string; type: string }[]
}

/** The cache's name, the entries' address and the mark of a share that could
 *  not be kept, spelled as in `public/sw.js`. */
const CACHE_PREFIX = 'iii-console-shared-'
const ENTRY_PATH = 'share/'
const FAILED_MARK = 'share-failed'

const DAY_MS = 24 * 60 * 60 * 1000

/** The words of a share, each once: many apps put the link in the text too. */
function sharedText({ title, text, url }: SharedInEntry): string {
  const lines: string[] = []
  for (const line of [text, url, title]) {
    const words = line.trim()
    if (words && !lines.some((kept) => kept.includes(words))) lines.push(words)
  }
  return lines.join('\n')
}

interface SharedInState {
  shares: readonly SharedIn[]
  /** Something was shared and could not be kept. */
  failed: boolean
}

let state: SharedInState = { shares: [], failed: false }
const listeners = new Set<() => void>()

function publish(next: Partial<SharedInState>): void {
  state = { ...state, ...next }
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

const scopeUrl = () => new URL('./', document.baseURI).href

/** The share cache, or `null` where none was ever kept. */
async function openCache(): Promise<Cache | null> {
  // Missing on http, where the console can't be installed either.
  if (typeof caches === 'undefined') return null
  const name = `${CACHE_PREFIX}${new URL(scopeUrl()).pathname}`
  return (await caches.has(name)) ? caches.open(name) : null
}

/** `<time>-<random>` for a share, `<time>-<random>/<n>` for its files. */
const timeOf = (id: string) => Number.parseInt(id, 10)

/** Read the shares that wait, oldest first. One that can't be read is left
 *  out and does not keep the others back. */
export async function loadSharedIn(): Promise<void> {
  const here = new URL(window.location.href)
  if (here.searchParams.has(FAILED_MARK)) {
    here.searchParams.delete(FAILED_MARK)
    window.history.replaceState(window.history.state, '', here)
    publish({ failed: true })
  }
  const cache = await openCache()
  if (!cache) return
  const root = `${scopeUrl()}${ENTRY_PATH}`
  const kept = (await cache.keys()).map(({ url }) => url.slice(root.length))
  const ids = kept.filter((id) => /^\d+-[^/]+$/.test(id))
  // Files whose share never came, or went before them.
  for (const id of kept) {
    const [share, file] = id.split('/')
    const old = Date.now() - timeOf(id) > DAY_MS
    if (file !== undefined && old && !ids.includes(share)) {
      await cache.delete(`${root}${id}`)
    }
  }
  const shares: SharedIn[] = []
  for (const id of ids.sort((a, b) => timeOf(a) - timeOf(b))) {
    try {
      const entry: SharedInEntry | undefined = await (
        await cache.match(`${root}${id}`)
      )?.json()
      if (!entry) continue
      const addedTo = state.shares.find((share) => share.id === id)?.addedTo
      shares.push({ id, text: sharedText(entry), files: entry.files, addedTo })
    } catch (error) {
      console.error('[iii-pwa] a share could not be read', error)
    }
  }
  publish({ shares })
}

/** The files of a share. Throws when one is gone, so none is left out silently. */
export async function sharedInFiles(share: SharedIn): Promise<File[]> {
  const cache = await openCache()
  return Promise.all(
    share.files.map(async ({ name, type }, index) => {
      const stored = await cache?.match(
        `${scopeUrl()}${ENTRY_PATH}${share.id}/${index}`,
      )
      if (!stored) throw new Error(`${name} is gone`)
      return new File([await stored.blob()], name, { type })
    }),
  )
}

/** The share is in this chat's draft now. It stays kept until that is sent. */
export function markSharedInAdded(id: string, conversationId: string): void {
  publish({
    shares: state.shares.map((share) =>
      share.id === id ? { ...share, addedTo: conversationId } : share,
    ),
  })
}

export async function discardSharedIn(id: string): Promise<void> {
  const share = state.shares.find((each) => each.id === id)
  if (!share) return
  publish({ shares: state.shares.filter((each) => each.id !== id) })
  const cache = await openCache()
  const url = `${scopeUrl()}${ENTRY_PATH}${id}`
  await cache?.delete(url)
  for (const index of share.files.keys()) await cache?.delete(`${url}/${index}`)
}

export function dismissSharedInFailure(): void {
  publish({ failed: false })
}

/**
 * A message went out from this chat: the shares it carries are done with. One
 * that was changed or taken out of the draft stays in the list.
 */
export function sharedInSent(
  conversationId: string,
  message: { text: string; attachments: readonly { name: string }[] },
): void {
  const names = new Set(message.attachments.map(({ name }) => name))
  for (const share of state.shares) {
    if (share.addedTo !== conversationId) continue
    if (!message.text.includes(share.text)) continue
    if (!share.files.every(({ name }) => names.has(name))) continue
    void discardSharedIn(share.id).catch((error: unknown) => {
      console.error('[iii-pwa] a sent share could not be cleared', error)
    })
  }
}

/** Something waits that this page has not put into a message yet. */
export function hasSharedIn(): boolean {
  return state.failed || state.shares.some((share) => !share.addedTo)
}

export function useSharedIn(): SharedInState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => state,
  )
}
