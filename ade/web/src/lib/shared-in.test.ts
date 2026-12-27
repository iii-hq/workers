import { readFileSync } from 'node:fs'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { takeSharedIn } from './shared-in'

// The real public/sw.js writes the share and the console's own code takes it:
// the two spell the cache and its addresses separately.
const source = readFileSync(
  new URL('../../public/sw.js', import.meta.url),
  'utf8',
).replaceAll('__SHELL_VERSION__', 'release-2')
const scope = 'http://ade.test/console/'

type Input = Request | string
const keyOf = (input: Input) => (typeof input === 'string' ? input : input.url)

/** The browser's Cache storage; `full` refuses files the way a full disk does. */
function cacheStorage() {
  const stores = new Map<string, Map<string, Response>>()
  const storage = {
    full: false,
    names: () => [...stores.keys()],
    has: async (name: string) => stores.has(name),
    keys: async () => [...stores.keys()],
    delete: async (name: string) => stores.delete(name),
    open: async (name: string) => {
      const entries = stores.get(name) ?? new Map<string, Response>()
      stores.set(name, entries)
      return {
        put: async (input: Input, response: Response) => {
          if (storage.full && /\/\d+$/.test(keyOf(input)))
            throw new DOMException('full', 'QuotaExceededError')
          entries.set(keyOf(input), response)
        },
        match: async (input: Input) => entries.get(keyOf(input))?.clone(),
        delete: async (input: Input) => entries.delete(keyOf(input)),
        keys: async () => [...entries.keys()].map((url) => ({ url })),
      }
    },
  }
  return storage
}

let storage: ReturnType<typeof cacheStorage>
let handlers: Map<string, (event: unknown) => void>

beforeEach(() => {
  storage = cacheStorage()
  vi.stubGlobal('caches', storage)
  handlers = new Map()
  const self = {
    registration: { scope },
    clients: { claim: async () => {} },
    skipWaiting: async () => {},
    addEventListener: (type: string, handler: (event: unknown) => void) =>
      handlers.set(type, handler),
  }
  new Function('self', 'caches', 'fetch', source)(self, storage, vi.fn())
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

interface Fields {
  title?: string
  text?: string
  url?: string
  files?: File[]
}

/** Another app shares; the answer is what the phone then opens. */
async function share({ files = [], ...words }: Fields, path = 'share') {
  const form = new FormData()
  for (const [name, value] of Object.entries(words)) form.set(name, value)
  for (const file of files) form.append('files', file)
  let answer: Promise<Response> | undefined
  handlers.get('fetch')?.({
    request: {
      url: `${scope}${path}`,
      method: 'POST',
      mode: 'navigate',
      formData: async () => form,
    },
    respondWith: (response: Promise<Response>) => {
      answer = response
    },
  })
  return answer
}

describe('sharing into the console', () => {
  it('opens the console and hands it the words and files, once', async () => {
    const picture = new File(['pixels'], 'screen.png', { type: 'image/png' })
    const answer = await share({ text: 'Look at this', files: [picture] })
    expect(answer?.status).toBe(303)
    expect(answer?.headers.get('location')).toBe(scope)

    const [taken, ...more] = await takeSharedIn(scope)
    expect(more).toEqual([])
    expect(taken.text).toBe('Look at this')
    expect(taken.files.map(({ name, type }) => [name, type])).toEqual([
      ['screen.png', 'image/png'],
    ])
    expect(await taken.files[0].text()).toBe('pixels')
    expect(await takeSharedIn(scope)).toEqual([])
  })

  it.each<[string, Fields, string]>([
    [
      'the link an app also puts in the text',
      { text: 'Read https://a.test/x', url: 'https://a.test/x', title: 'Read' },
      'Read https://a.test/x',
    ],
    [
      'the link and the title apart',
      { url: 'https://a.test/x', title: 'An article' },
      'https://a.test/x\nAn article',
    ],
  ])('writes %s once', async (_, fields, text) => {
    await share(fields)
    expect(await takeSharedIn(scope)).toEqual([{ text, files: [] }])
  })

  it('keeps each of several shares, oldest first', async () => {
    vi.useFakeTimers({ now: 9 })
    await share({ text: 'first' })
    vi.setSystemTime(10)
    await share({ text: 'second' })
    const taken = await takeSharedIn(scope)
    expect(taken.map(({ text }) => text)).toEqual(['first', 'second'])
  })

  it('is handed to one of two tabs', async () => {
    await share({ text: 'once' })
    const both = await Promise.all([takeSharedIn(scope), takeSharedIn(scope)])
    expect(both.flat()).toHaveLength(1)
  })

  it('survives a new release', async () => {
    await share({ text: 'before the update' })
    const pending: Promise<unknown>[] = []
    handlers.get('activate')?.({
      waitUntil: (work: Promise<unknown>) => pending.push(work),
    })
    await Promise.all(pending)
    expect(await takeSharedIn(scope)).toHaveLength(1)
  })

  it('still brings the words when the files do not fit', async () => {
    storage.full = true
    await share({ text: 'Look', files: [new File(['x'], 'big.mov')] })
    const [taken] = await takeSharedIn(scope)
    expect(taken.files).toEqual([])
    expect(taken.text).toContain('Look')
    expect(taken.text).toContain('did not fit')
  })

  it('leaves every other request that is sent alone', async () => {
    expect(await share({ text: 'x' }, 'probe')).toBeUndefined()
    expect(storage.names()).toEqual([])
    expect(await takeSharedIn(scope)).toEqual([])
  })
})
