import { readFileSync } from 'node:fs'
import { describe, expect, it, vi } from 'vitest'

// The real public/sw.js, with the version the ADE server stamps in.
const source = readFileSync(
  new URL('../../public/sw.js', import.meta.url),
  'utf8',
).replaceAll('__SHELL_VERSION__', 'release-2')

const scope = 'http://ade.test/'
const prefix = 'iii-console-shell---'
const current = `${prefix}release-2`
const manifestJson = JSON.stringify({
  icons: [{ src: './icons/icon.svg' }, { src: './icons/iii-192.png' }],
})
const shellHtml =
  '<link rel="manifest" href="./manifest.webmanifest" />' +
  '<link rel="icon" href="./icons/icon.svg" />' +
  '<script type="module" src="./assets/index-abc.js"></script>'

type Handler = (event: unknown) => void
type FetchInput = Request | string

const keyOf = (input: FetchInput) =>
  typeof input === 'string' ? input : input.url

function loadWorker(fetchImpl: (input: FetchInput) => Promise<Response>) {
  const stores = new Map<string, Map<string, Response>>()
  const open = async (name: string) => {
    let store = stores.get(name)
    if (!store) {
      store = new Map()
      stores.set(name, store)
    }
    const entries = store
    return {
      put: async (input: FetchInput, response: Response) => {
        entries.set(keyOf(input), response)
      },
      addAll: async (inputs: FetchInput[]) => {
        for (const input of inputs)
          entries.set(keyOf(input), await fetch(input))
      },
    }
  }
  const caches = {
    open,
    keys: async () => [...stores.keys()],
    delete: async (name: string) => stores.delete(name),
    match: async (input: FetchInput) => {
      for (const store of stores.values()) {
        const hit = store.get(keyOf(input))
        if (hit) return hit.clone()
      }
      return undefined
    },
  }
  const fetch = vi.fn((input: FetchInput, _init?: RequestInit) =>
    fetchImpl(input),
  )
  const handlers = new Map<string, Handler>()
  const self = {
    registration: { scope },
    clients: { claim: async () => {} },
    skipWaiting: async () => {},
    addEventListener: (type: string, handler: Handler) =>
      handlers.set(type, handler),
  }
  new Function('self', 'caches', 'fetch', source)(self, caches, fetch)

  const dispatch = async (type: string, request?: Request) => {
    const pending: Promise<unknown>[] = []
    let response: Promise<Response | undefined> | undefined
    handlers.get(type)?.({
      request,
      waitUntil: (p: Promise<unknown>) => pending.push(p),
      respondWith: (p: Promise<Response | undefined>) => {
        response = p
      },
    })
    const answer = await response
    await Promise.all(pending)
    return answer
  }
  return { fetch, stores, dispatch }
}

const ok = (body: string, url = '') => {
  const response = new Response(body, { status: 200 })
  Object.defineProperty(response, 'url', { value: url })
  return response
}

// FetchEvent requests can carry a fragment and a navigate mode, which the
// Fetch API Request constructor refuses, so build the shape the worker reads.
const request = (url: string, mode = 'no-cors') =>
  ({ url, method: 'GET', mode }) as unknown as Request

describe('service worker', () => {
  it('refreshes the offline shell from a hash-routed navigation', async () => {
    const worker = loadWorker(async () => ok('<p>new shell</p>', scope))

    await worker.dispatch(
      'fetch',
      request(`${scope}#/worker/judge`, 'navigate'),
    )

    const shell = worker.stores.get(current)?.get(scope)
    expect(await shell?.text()).toBe('<p>new shell</p>')
  })

  it.each([`${scope}icons/icon.svg`, `${scope}manifest.webmanifest`])(
    'revalidates the fixed-name file %s and falls back to the cache offline',
    async (url) => {
      let online = true
      const worker = loadWorker(async () => {
        if (!online) throw new TypeError('offline')
        return ok('fresh')
      })

      const first = await worker.dispatch('fetch', request(url))
      expect(await first?.text()).toBe('fresh')
      expect(worker.fetch).toHaveBeenCalledWith(
        expect.objectContaining({ url }),
        { cache: 'no-cache' },
      )
      expect(worker.stores.get(current)?.has(url)).toBe(true)

      online = false
      const offline = await worker.dispatch('fetch', request(url))
      expect(await offline?.text()).toBe('fresh')
    },
  )

  it('answers a hashed asset from the cache without the network', async () => {
    const url = `${scope}assets/index-abc.js`
    const worker = loadWorker(async () => ok('asset'))
    await worker.dispatch('fetch', request(url))
    expect(worker.fetch).toHaveBeenCalledTimes(1)

    const again = await worker.dispatch('fetch', request(url))
    expect(await again?.text()).toBe('asset')
    expect(worker.fetch).toHaveBeenCalledTimes(1)
  })

  it('precaches fixed-name files past the HTTP cache on install', async () => {
    const worker = loadWorker(async (input) => {
      const url = keyOf(input)
      if (url === scope) return ok(shellHtml, scope)
      return ok(url.endsWith('.webmanifest') ? manifestJson : 'file')
    })

    await worker.dispatch('install')

    const modes = new Map(
      worker.fetch.mock.calls.map(([input, init]) => [
        keyOf(input),
        typeof input === 'string' ? init?.cache : input.cache,
      ]),
    )
    expect(modes.get(`${scope}icons/icon.svg`)).toBe('no-cache')
    expect(modes.get(`${scope}manifest.webmanifest`)).toBe('no-cache')
    // Named only by the manifest, yet what an installed app shows.
    expect(modes.get(`${scope}icons/iii-192.png`)).toBe('no-cache')
    expect(modes.get(`${scope}assets/index-abc.js`)).toBeUndefined()
    expect([...(worker.stores.get(current)?.keys() ?? [])]).toHaveLength(5)
  })

  it('drops older release caches on activate and keeps its own', async () => {
    const worker = loadWorker(async () => ok('x'))
    const { stores } = worker
    for (const name of [
      `${prefix}v4`,
      `${prefix}release-1`,
      current,
      'other',
    ]) {
      stores.set(name, new Map())
    }

    await worker.dispatch('activate')

    expect([...stores.keys()].sort()).toEqual([current, 'other'])
  })
})
