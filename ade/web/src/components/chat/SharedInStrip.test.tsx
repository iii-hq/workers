// @vitest-environment jsdom

import { Blob as NodeBlob, File as NodeFile } from 'node:buffer'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { areAttachments } from '@/lib/attachments/from-files'

// The real public/sw.js keeps the share and the console's own code lists it:
// the two spell the cache and its addresses separately.
const source = readFileSync(
  join(dirname(fileURLToPath(import.meta.url)), '../../../public/sw.js'),
  'utf8',
).replaceAll('__SHELL_VERSION__', 'release-2')
const scope = `${window.location.origin}/console/`

type Input = Request | string
const keyOf = (input: Input) => (typeof input === 'string' ? input : input.url)

/** The browser's Cache storage; `full` refuses files the way a full disk does,
 *  `fullForEntries` the share itself. */
function cacheStorage() {
  const stores = new Map<string, Map<string, Response>>()
  const storage = {
    full: false,
    fullForEntries: false,
    broken: false,
    names: () => [...stores.keys()],
    has: async (name: string) => stores.has(name),
    keys: async () => [...stores.keys()],
    delete: async (name: string) => stores.delete(name),
    open: async (name: string) => {
      if (storage.broken) throw new Error('no storage')
      const entries = stores.get(name) ?? new Map<string, Response>()
      stores.set(name, entries)
      return {
        put: async (input: Input, response: Response) => {
          const refused = /\/\d+$/.test(keyOf(input))
            ? storage.full
            : storage.fullForEntries
          if (refused) throw new DOMException('full', 'QuotaExceededError')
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

let root: Root
let storage: ReturnType<typeof cacheStorage>
let handlers: Map<string, (event: unknown) => void>
/** Files are read for their preview once this is done. */
let reading: Promise<void>

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.history.replaceState(null, '', scope)
  storage = cacheStorage()
  vi.stubGlobal('caches', storage)
  // jsdom's File and Blob are none that Node's Response can read, nor can its
  // FileReader read Node's.
  vi.stubGlobal('File', NodeFile)
  vi.stubGlobal('Blob', NodeBlob)
  reading = Promise.resolve()
  vi.stubGlobal(
    'FileReader',
    class {
      result = 'data:,'
      onload = () => {}
      readAsDataURL = () => void reading.then(() => this.onload())
    },
  )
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

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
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
async function share(
  { files = [], ...words }: Fields,
  path = 'share',
  into = 'document',
  arrives: Promise<unknown> = Promise.resolve(),
) {
  // Only what the service worker asks of a form.
  const form = {
    get: (name: string) => (words as Record<string, string>)[name] ?? null,
    getAll: (name: string) => (name === 'files' ? files : []),
  }
  let answer: Promise<Response> | undefined
  handlers.get('fetch')?.({
    request: {
      url: `${scope}${path}`,
      method: 'POST',
      mode: 'navigate',
      destination: into,
      formData: async () => {
        await arrives
        return form
      },
    },
    respondWith: (response: Promise<Response>) => {
      answer = response
    },
  })
  return answer
}

/** Opens the console anew, as a share or a reload does. */
async function openConsole(address = scope, composerId?: string | null) {
  if (document.body.firstChild) await act(async () => root.unmount())
  document.body.innerHTML = ''
  window.history.replaceState(null, '', address)
  vi.resetModules()
  const shared = await import('@/lib/shared-in')
  const bus = await import('@/lib/composer-insert')
  const { SharedInStrip } = await import('./SharedInStrip')
  const words: string[] = []
  const files: string[] = []
  const contents: string[] = []
  bus.onComposerInsert(({ text, submit }) => {
    expect(submit).toBe(false)
    words.push(text)
  }, 'box')
  bus.onComposerAttach((added) => {
    // Ready ones: they are in the message in the same moment as the words.
    if (!areAttachments(added)) throw new Error('not read yet')
    files.push(...added.map(({ name }) => name))
    for (const { file } of added)
      void file?.text().then((it) => contents.push(it))
  }, 'box')
  const arrived = shared.sharedInArrived()
  await shared.loadSharedIn()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <TooltipProvider>
        <SharedInStrip composerId={composerId === null ? undefined : 'box'} />
      </TooltipProvider>,
    ),
  )
  return {
    shared,
    arrived,
    words,
    files,
    contents,
    rows: () =>
      [...document.querySelectorAll('li > span:first-child')].map(
        (row) => row.textContent,
      ),
    press: (label: string) =>
      act(async () => {
        document
          .querySelector<HTMLElement>(`button[aria-label^="${label}"]`)
          ?.click()
        await new Promise((resolve) => setTimeout(resolve, 0))
      }),
    send: () => act(async () => shared.hideAddedSharedIn()),
  }
}

const picture = () => new File(['pixels'], 'screen.png', { type: 'image/png' })

describe('sharing into the console', () => {
  it('waits above the message box and is added, never sent', async () => {
    const answer = await share({ text: 'Look at this', files: [picture()] })
    expect(answer?.status).toBe(303)
    const address = answer?.headers.get('location') ?? ''
    const page = await openConsole(address)
    // The mark leads to the chat once, not after every reload.
    expect(page.arrived).toBe(true)
    expect(window.location.href).toBe(scope)
    expect(page.rows()).toEqual(['screen.png · Look at this'])
    expect(page.words).toEqual([])
    await page.press('Add to message')
    expect(page.words).toEqual(['Look at this'])
    expect(page.files).toEqual(['screen.png'])
    expect(page.contents).toEqual(['pixels'])
    expect(document.querySelector('[role="status"]')?.textContent).toBe('Added')
    expect((await openConsole()).arrived).toBe(false)
  })

  it('puts words and files into the message in one go', async () => {
    let read = () => {}
    reading = new Promise((resolve) => {
      read = resolve
    })
    await share({ text: 'Look', files: [picture()] })
    const page = await openConsole()
    await page.press('Add to message')
    expect([page.words, page.files]).toEqual([[], []])
    expect(document.body.textContent).not.toContain('Added')
    await act(async () => {
      read()
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect([page.words, page.files]).toEqual([['Look'], ['screen.png']])
    expect(document.body.textContent).toContain('Added')
  })

  it('is added even when that can not be written down', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    await share({ text: 'Look' })
    const page = await openConsole()
    storage.fullForEntries = true
    await page.press('Add to message')
    expect(page.words).toEqual(['Look'])
    expect(document.body.textContent).toContain('Added')
    expect(document.querySelector('[role="alert"]')).toBeNull()
    expect(logged).toHaveBeenCalledOnce()
    logged.mockRestore()
  })

  it('does not come back when it is discarded while it is added', async () => {
    let last = Promise.resolve()
    const names: string[] = []
    vi.stubGlobal('navigator', {
      locks: {
        request: (name: string, work: () => Promise<void>) => {
          names.push(name)
          last = last.then(work)
          return last
        },
      },
    })
    await share({ text: 'Look', files: [picture()] })
    const { shared } = await openConsole()
    const cache = await storage.open(storage.names()[0])
    const [{ url }] = (await cache.keys()).filter(
      (key) => !key.url.endsWith('/0'),
    )
    const id = url.split('/').at(-1) ?? ''
    await Promise.all([
      shared.markSharedInAdded(id),
      shared.discardSharedIn(id),
    ])
    expect(new Set(names).size).toBe(1)
    expect(await cache.keys()).toEqual([])
  })

  it('leaves no files behind when the share itself could not be kept', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    storage.fullForEntries = true
    const answer = await share({ text: 'Look', files: [picture()] })
    expect(answer?.headers.get('location')).toBe(`${scope}?share-failed`)
    const cache = await storage.open(storage.names()[0])
    expect(await cache.keys()).toEqual([])
    logged.mockRestore()
  })

  it('is out of the way after a send, and there again if that was lost', async () => {
    await share({ text: 'Look', files: [picture()] })
    await share({ text: 'not added' })
    let page = await openConsole()
    await page.press('Add to message: screen.png')
    await page.send()
    expect(page.rows()).toEqual(['not added'])

    // The next page has it, says that it was added, and can add it again.
    page = await openConsole()
    expect(page.rows()).toHaveLength(2)
    await page.press('Add again: screen.png')
    expect(page.files).toEqual(['screen.png'])
  })

  it('goes by itself a day after it was added, never before', async () => {
    await share({ text: 'added', files: [picture()] })
    await share({ text: 'waits' })
    await (await openConsole()).press('Add to message: screen.png')
    const day = 24 * 60 * 60 * 1000
    const now = vi.spyOn(Date, 'now')
    const start = Date.now()
    now.mockReturnValue(start + day - 60_000)
    expect((await openConsole()).rows()).toHaveLength(2)
    now.mockReturnValue(start + 2 * day)
    expect((await openConsole()).rows()).toEqual(['waits'])
    const cache = await storage.open(storage.names()[0])
    expect(await cache.keys()).toHaveLength(1)
    now.mockRestore()
  })

  it('stays out of the message when a file is too big for one', async () => {
    const big = new File(['x'], 'film.mov')
    await share({ text: 'Look', files: [big] })
    const page = await openConsole()
    vi.stubGlobal(
      'File',
      class extends NodeFile {
        override get size() {
          return 60 * 1024 * 1024
        }
      },
    )
    await page.press('Add to message')
    expect(page.words).toEqual([])
    expect(document.body.textContent).toContain('Files can be up to 50 MB')
    expect(document.body.textContent).not.toContain('Added')
  })

  it('says so when another tab discarded it', async () => {
    await share({ text: 'Look' })
    const page = await openConsole()
    const cache = await storage.open(storage.names()[0])
    for (const { url } of await cache.keys()) await cache.delete(url)
    await page.press('Add to message')
    expect(page.words).toEqual([])
    expect(document.body.textContent).toContain('it was discarded')
  })

  it('can be seen, not added, in a chat nobody can write in', async () => {
    await share({ text: 'Look' })
    const page = await openConsole(scope, null)
    expect(page.rows()).toEqual(['Look'])
    expect(document.querySelector('[aria-label^="Add"]')).toBeNull()
    expect(document.body.textContent).toContain('Open another chat')
  })

  it('refuses what no person shares, and keeps what waits already', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    const failed = `${scope}?share-failed`
    const huge = await share({ text: 'x'.repeat(200_001) })
    expect(huge?.headers.get('location')).toBe(failed)
    const files = Array.from({ length: 51 }, picture)
    expect((await share({ files }))?.headers.get('location')).toBe(failed)

    for (let n = 0; n < 49; n++) await share({ text: `share ${n}` })
    // Two at once, and room for one.
    const [last, more] = await Promise.all([
      share({ text: 'the last one' }),
      share({ text: 'one too many' }),
    ])
    expect(last?.headers.get('location')).toBe(`${scope}?shared`)
    expect(more?.headers.get('location')).toBe(failed)
    const page = await openConsole()
    expect(page.rows()).toHaveLength(50)
    await act(async () => {
      const all = [...document.querySelectorAll('button')]
      all.find(({ textContent }) => textContent === 'Discard all')?.click()
      await new Promise((resolve) => setTimeout(resolve, 20))
    })
    expect(page.rows()).toEqual([])
    expect((await openConsole()).rows()).toEqual([])
    logged.mockRestore()
  })

  it('shows a short label for a long share, and adds all of it', async () => {
    const text = 'word '.repeat(2000).trim()
    await share({ text })
    const page = await openConsole()
    expect(page.rows()[0]?.length).toBeLessThanOrEqual(160)
    await page.press('Add to message')
    expect(page.words).toEqual([text])
  })

  it('does not wait for the slow file of another share', async () => {
    let arrive = () => {}
    const slow = share(
      { files: [picture()] },
      'share',
      'document',
      new Promise<void>((resolve) => {
        arrive = resolve
      }),
    )
    const quick = await share({ text: 'Look' })
    expect(quick?.headers.get('location')).toBe(`${scope}?shared`)
    arrive()
    await slow
    expect((await openConsole()).rows()).toHaveLength(2)
  })

  it('is not taken into a frame on another page', async () => {
    expect(await share({ text: 'x' }, 'share', 'iframe')).toBeUndefined()
  })

  it('ignores a share of nothing but spaces', async () => {
    await share({ text: ' \n' })
    expect((await openConsole()).rows()).toEqual([])
  })

  it('keeps each of several shares, oldest first, until discarded', async () => {
    const now = vi.spyOn(Date, 'now')
    now.mockReturnValue(9)
    await share({ text: 'first', files: [picture()] })
    now.mockReturnValue(10)
    await share({ text: 'second' })
    let page = await openConsole()
    expect(page.rows()).toEqual(['screen.png · first', 'second'])
    await page.press('Discard: screen.png')
    expect(page.rows()).toEqual(['second'])
    page = await openConsole()
    expect(page.rows()).toEqual(['second'])
    now.mockRestore()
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
    const page = await openConsole()
    await page.press('Add to message')
    expect(page.words).toEqual([text])
  })

  it('adds nothing when one of its files is gone, and says so', async () => {
    await share({ text: 'Look', files: [picture()] })
    const cache = await storage.open(storage.names()[0])
    const file = (await cache.keys()).find(({ url }) => url.endsWith('/0'))
    await cache.delete(file?.url ?? '')
    const page = await openConsole()
    await page.press('Add to message')
    expect(page.words).toEqual([])
    expect(document.body.textContent).toContain('screen.png is gone')
    expect(page.rows()).toHaveLength(1)
  })

  it('does not let a damaged share keep the others back', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    await share({ text: 'fine' })
    const cache = await storage.open(storage.names()[0])
    await cache.put(`${scope}share/1-damaged`, new Response('{'))
    expect((await openConsole()).rows()).toEqual(['fine'])
    expect(logged).toHaveBeenCalledOnce()
    logged.mockRestore()
  })

  it('clears files whose share never came, after a day', async () => {
    await share({ text: 'fine', files: [picture()] })
    const cache = await storage.open(storage.names()[0])
    await cache.put(`${scope}share/1-old/0`, new Response('x'))
    await cache.put(`${scope}share/${Date.now()}-new/0`, new Response('x'))
    await openConsole()
    const left = (await cache.keys()).map(({ url }) => url)
    expect(left).toHaveLength(3)
    expect(left.some((url) => url.includes('1-old'))).toBe(false)
  })

  it('survives a new release', async () => {
    await share({ text: 'before the update' })
    const pending: Promise<unknown>[] = []
    handlers.get('activate')?.({
      waitUntil: (work: Promise<unknown>) => pending.push(work),
    })
    await Promise.all(pending)
    expect((await openConsole()).rows()).toEqual(['before the update'])
  })

  it('still brings the words when the files do not fit', async () => {
    storage.full = true
    await share({ text: 'Look', files: [new File(['x'], 'big.mov')] })
    const page = await openConsole()
    await page.press('Add to message')
    expect(page.files).toEqual([])
    expect(page.words[0]).toContain('Look')
    expect(page.words[0]).toContain('did not fit')
  })

  it('says when a share could not be kept at all', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => {})
    storage.broken = true
    const answer = await share({ text: 'lost' })
    storage.broken = false
    const page = await openConsole(answer?.headers.get('location') ?? '')
    expect(document.body.textContent).toContain('could not be kept')
    expect(window.location.href).toBe(scope)
    await page.press('Dismiss')
    expect(document.querySelector('section')).toBeNull()
    logged.mockRestore()
  })

  it('leaves every other request that is sent alone', async () => {
    expect(await share({ text: 'x' }, 'probe')).toBeUndefined()
    expect(storage.names()).toEqual([])
    expect((await openConsole()).rows()).toEqual([])
  })
})
