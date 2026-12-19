/* iii Console service worker.
 *
 * The Console is an online application: engine state, WebSockets, probes and
 * injected worker UIs must never be answered from an offline cache. Only the
 * application shell and immutable/static presentation assets are retained so
 * an installed Console can open into its normal disconnected state and
 * reconnect when the server becomes reachable again. The `vendor/` shims are
 * part of the injected-UI contract: their file names never change while
 * their export lists do, so a cache-first copy would strand every worker page
 * that imports a newer export.
 *
 * The ADE replaces `__SHELL_VERSION__` with a hash of the shell it serves, so
 * every release changes these bytes: the browser installs the new worker,
 * which precaches the new shell and deletes the older releases' caches.
 * Only content-hashed `assets/` are served cache-first; `icons/` and the
 * manifest keep fixed names across releases, so they are revalidated and
 * the cached copy only answers when the network fails.
 */

const scopeUrl = new URL(self.registration.scope)
const scopePath = scopeUrl.pathname.endsWith('/')
  ? scopeUrl.pathname
  : `${scopeUrl.pathname}/`
const scopeKey = scopePath.replace(/[^a-z0-9]/gi, '-') || 'root'
const cachePrefix = `iii-console-shell-${scopeKey}-`
const cacheName = `${cachePrefix}__SHELL_VERSION__`
const shellUrl = new URL('./', self.registration.scope).href

function relativePath(url) {
  if (url.origin !== scopeUrl.origin || !url.pathname.startsWith(scopePath)) {
    return null
  }
  return url.pathname.slice(scopePath.length)
}

function isHashedAsset(path) {
  return path.startsWith('assets/')
}

function isFixedNameAsset(path) {
  return path.startsWith('icons/') || path === 'manifest.webmanifest'
}

function isStaticAsset(path) {
  return isHashedAsset(path) || isFixedNameAsset(path)
}

function storeCopy(event, request, response) {
  if (!response.ok) return
  const copy = response.clone()
  event.waitUntil(
    caches.open(cacheName).then((cache) => cache.put(request, copy)),
  )
}

async function cacheApplicationShell() {
  const response = await fetch(shellUrl, { cache: 'no-cache' })
  if (!response.ok) {
    throw new Error(`unable to cache Console shell: HTTP ${response.status}`)
  }

  const html = await response.clone().text()
  const staticUrls = Array.from(
    html.matchAll(/\b(?:href|src)=["']([^"']+)["']/g),
    ([, value]) => new URL(value, shellUrl),
  ).filter((url) => {
    const path = relativePath(url)
    return path !== null && isStaticAsset(path)
  })

  const hrefs = new Set(staticUrls.map((url) => url.href))
  const manifestUrl = staticUrls.find(
    (url) => relativePath(url) === 'manifest.webmanifest',
  )
  if (manifestUrl) {
    // Installed apps show icons only the manifest names; refresh those too.
    const manifest = await fetch(manifestUrl.href, { cache: 'no-cache' })
    const { icons = [] } = manifest.ok
      ? await manifest.json().catch(() => ({}))
      : {}
    for (const { src } of icons) {
      const url = new URL(src, manifestUrl)
      const path = relativePath(url)
      if (path !== null && isStaticAsset(path)) hrefs.add(url.href)
    }
  }

  const cache = await caches.open(cacheName)
  await cache.put(shellUrl, response)
  await cache.addAll(
    Array.from(hrefs, (href) =>
      isHashedAsset(relativePath(new URL(href)))
        ? href
        : // Skips an HTTP-cache copy an older release marked immutable.
          new Request(href, { cache: 'no-cache' }),
    ),
  )
}

self.addEventListener('install', (event) => {
  event.waitUntil(cacheApplicationShell().then(() => self.skipWaiting()))
})

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((names) =>
        Promise.all(
          names
            .filter(
              (name) => name.startsWith(cachePrefix) && name !== cacheName,
            )
            .map((name) => caches.delete(name)),
        ),
      )
      .then(() => self.clients.claim()),
  )
})

self.addEventListener('fetch', (event) => {
  const { request } = event
  if (request.method !== 'GET') return

  const url = new URL(request.url)
  // Hash routes reach the worker with their fragment; the shell has none.
  url.hash = ''
  const path = relativePath(url)
  if (path === null) return

  if (request.mode === 'navigate') {
    event.respondWith(
      fetch(request)
        .then((response) => {
          if (
            response.ok &&
            url.href === shellUrl &&
            response.url === shellUrl
          ) {
            const copy = response.clone()
            event.waitUntil(
              caches.open(cacheName).then((cache) => cache.put(shellUrl, copy)),
            )
          }
          return response
        })
        .catch(() => caches.match(shellUrl)),
    )
    return
  }

  if (isFixedNameAsset(path)) {
    event.respondWith(
      fetch(request, { cache: 'no-cache' })
        .then((response) => {
          storeCopy(event, request, response)
          return response
        })
        .catch(() => caches.match(request)),
    )
    return
  }

  if (!isHashedAsset(path)) return

  event.respondWith(
    caches.match(request).then(
      (cached) =>
        cached ??
        fetch(request).then((response) => {
          storeCopy(event, request, response)
          return response
        }),
    ),
  )
})
