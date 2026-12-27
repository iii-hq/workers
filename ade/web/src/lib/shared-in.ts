/**
 * What another app on the phone shared into the installed console. The
 * manifest names `./share` as the place; the service worker (`public/sw.js`)
 * answers that request, keeps the share in a cache of its own and opens the
 * console, which turns it into an unsent draft. Any page can send a form
 * there too, so a share is only ever a draft: a person reads and sends it.
 */
export interface SharedIn {
  text: string
  files: File[]
}

/** One share as `public/sw.js` writes it; its files lie beside it. */
interface SharedInEntry {
  title: string
  text: string
  url: string
  files: { name: string; type: string }[]
}

/** The cache's name and the entries' address, spelled as in `public/sw.js`. */
const CACHE_PREFIX = 'iii-console-shared-'
const ENTRY_PATH = 'share/'

/** The words of a share, each once: many apps put the link in the text too. */
function sharedText({ title, text, url }: SharedInEntry): string {
  const lines: string[] = []
  for (const line of [text, url, title]) {
    const words = line.trim()
    if (words && !lines.some((kept) => kept.includes(words))) lines.push(words)
  }
  return lines.join('\n')
}

/**
 * Take the shares that wait, oldest first. Each is handed out once, also with
 * the console open in two tabs.
 */
export async function takeSharedIn(
  scope: string = new URL('./', document.baseURI).href,
): Promise<SharedIn[]> {
  // Missing on http, where the console can't be installed either.
  if (typeof caches === 'undefined') return []
  const name = `${CACHE_PREFIX}${new URL(scope).pathname}`
  if (!(await caches.has(name))) return []
  const cache = await caches.open(name)
  const entryUrl = `${scope}${ENTRY_PATH}`
  const urls = (await cache.keys())
    .map((request) => request.url)
    .filter((url) => /^\d+-[^/]+$/.test(url.slice(entryUrl.length)))
    .sort((a, b) => timeOf(a, entryUrl) - timeOf(b, entryUrl))
  const shares: SharedIn[] = []
  for (const url of urls) {
    const entry = (await (await cache.match(url))?.json()) as
      | SharedInEntry
      | undefined
    if (!entry) continue
    const files: File[] = []
    for (const [index, { name, type }] of entry.files.entries()) {
      const stored = await cache.match(`${url}/${index}`)
      if (stored) files.push(new File([await stored.blob()], name, { type }))
    }
    // Only one tab's delete finds it, and that tab has the share.
    if (!(await cache.delete(url))) continue
    for (const index of entry.files.keys())
      await cache.delete(`${url}/${index}`)
    shares.push({ text: sharedText(entry), files })
  }
  return shares
}

function timeOf(url: string, entryUrl: string): number {
  return Number.parseInt(url.slice(entryUrl.length), 10)
}
