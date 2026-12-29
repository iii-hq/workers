import { useSyncExternalStore } from 'react'

/**
 * What another app on the phone shared into the installed console. The
 * manifest names `./share` as the place; the service worker (`public/sw.js`)
 * answers that request, keeps the share in a cache of its own and opens the
 * console, which lists it above the message box.
 *
 * A share stays in that cache until somebody discards it, or a day after it was
 * added to a message: a draft can still lose its files to a reload, and a send
 * can fail. It never touches a draft by itself: any web page can send a form
 * there too.
 */
export interface SharedIn {
  id: string
  text: string
  files: { name: string; type: string }[]
  /** When it was last put into a message. */
  addedAt?: number
}

/** One share as `public/sw.js` writes it; its files lie beside it. */
interface SharedInEntry {
  title: string
  text: string
  url: string
  files: { name: string; type: string }[]
  /** Written by the console, not by the service worker. */
  addedAt?: number
}

/** The cache's name, the entries' address, and the marks on the console's
 *  address for a share that came and one that could not be kept, spelled as in
 *  `public/sw.js`. */
const CACHE_PREFIX = 'iii-console-shared-'
const ENTRY_PATH = 'share/'
const ARRIVED_MARK = 'shared'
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

/** What this page discarded; a read that began before must not bring it back. */
const discarded = new Set<string>()
/** Added, and a send was started since: kept, but out of the way on this page. */
const sent = new Set<string>()

/**
 * Whether this page was opened by a share. True once: the mark goes from the
 * address, so a reload doesn't lead back to the chat.
 */
export function sharedInArrived(): boolean {
  const here = new URL(window.location.href)
  const failed = here.searchParams.has(FAILED_MARK)
  if (!failed && !here.searchParams.has(ARRIVED_MARK)) return false
  here.searchParams.delete(ARRIVED_MARK)
  here.searchParams.delete(FAILED_MARK)
  window.history.replaceState(window.history.state, '', here)
  if (failed) publish({ failed })
  return true
}

/** Read the shares that wait, oldest first. One that can't be read is left
 *  out and does not keep the others back. */
export async function loadSharedIn(): Promise<void> {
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
      const { files, addedAt } = entry
      if (addedAt !== undefined && Date.now() - addedAt > DAY_MS) {
        await clear(cache, id, files.length)
        continue
      }
      shares.push({ id, text: sharedText(entry), files, addedAt })
    } catch (error) {
      console.error('[iii-pwa] a share could not be read', error)
    }
  }
  publish({
    shares: shares.filter(({ id }) => !discarded.has(id) && !sent.has(id)),
  })
}

/** Changes to one share take turns, in every tab: "Added" written late would
 *  bring back what another tab discarded. */
function inTurn(url: string, change: () => Promise<void>): Promise<void> {
  return navigator.locks
    ? navigator.locks.request(`iii-shared-in ${url}`, change)
    : change()
}

/** The share first: from then on it is gone for every tab. */
function clear(cache: Cache, id: string, files: number): Promise<void> {
  const url = `${scopeUrl()}${ENTRY_PATH}${id}`
  return inTurn(url, async () => {
    await cache.delete(url)
    for (let index = 0; index < files; index++) {
      await cache.delete(`${url}/${index}`)
    }
  })
}

/** The files of a share. Throws when it or one of them is gone, so nothing is
 *  left out silently. */
export async function sharedInFiles(share: SharedIn): Promise<File[]> {
  const cache = await openCache()
  const url = `${scopeUrl()}${ENTRY_PATH}${share.id}`
  if (!(await cache?.match(url))) throw new Error('it was discarded')
  return Promise.all(
    share.files.map(async ({ name, type }, index) => {
      const stored = await cache?.match(`${url}/${index}`)
      if (!stored) throw new Error(`${name} is gone`)
      return new File([await stored.blob()], name, { type })
    }),
  )
}

/** The share is in a message now, also for a page loaded later. It is there
 *  whether or not that can be written down: then the next page offers it as if
 *  it had not been added. */
export async function markSharedInAdded(id: string): Promise<void> {
  const addedAt = Date.now()
  publish({
    shares: state.shares.map((share) =>
      share.id === id ? { ...share, addedAt } : share,
    ),
  })
  const url = `${scopeUrl()}${ENTRY_PATH}${id}`
  try {
    const cache = await openCache()
    await inTurn(url, async () => {
      const entry: SharedInEntry | undefined = await (
        await cache?.match(url)
      )?.json()
      if (!entry) return
      await cache?.put(url, new Response(JSON.stringify({ ...entry, addedAt })))
    })
  } catch (error) {
    console.error('[iii-pwa] could not note that a share was added', error)
  }
}

export async function discardSharedIn(id: string): Promise<void> {
  const share = state.shares.find((each) => each.id === id)
  if (!share) return
  const cache = await openCache()
  if (cache) await clear(cache, id, share.files.length)
  discarded.add(id)
  publish({ shares: state.shares.filter((each) => each.id !== id) })
}

/** Every share in the list, one after the other. */
export async function discardAllSharedIn(): Promise<void> {
  for (const { id } of state.shares) await discardSharedIn(id)
}

/** A send was started on this page: what was added leaves the list. The cache
 *  keeps it, in case the message comes back. */
export function hideAddedSharedIn(): void {
  const added = state.shares.filter((share) => share.addedAt !== undefined)
  if (added.length === 0) return
  for (const { id } of added) sent.add(id)
  publish({ shares: state.shares.filter((share) => !sent.has(share.id)) })
}

export function dismissSharedInFailure(): void {
  publish({ failed: false })
}

export function useSharedIn(): SharedInState {
  return useSyncExternalStore(
    subscribe,
    () => state,
    () => state,
  )
}
