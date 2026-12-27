// @vitest-environment jsdom

import { readFileSync } from 'node:fs'
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'

// The real public/sw.js keeps the share and the console's own code lists it:
// the two spell the cache and its addresses separately.
const source = readFileSync(
  new URL('../../../public/sw.js', import.meta.url),
  'utf8',
).replaceAll('__SHELL_VERSION__', 'release-2')
const scope = `${window.location.origin}/console/`

type Input = Request | string
const keyOf = (input: Input) => (typeof input === 'string' ? input : input.url)

/** The browser's Cache storage; `full` refuses files the way a full disk does. */
function cacheStorage() {
  const stores = new Map<string, Map<string, Response>>()
  const storage = {
    full: false,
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

let root: Root
let storage: ReturnType<typeof cacheStorage>
let handlers: Map<string, (event: unknown) => void>

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.history.replaceState(null, '', scope)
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

/** Opens the console anew, as a share or a reload does. */
async function openConsole(address = scope) {
  if (document.body.firstChild) await act(async () => root.unmount())
  document.body.innerHTML = ''
  window.history.replaceState(null, '', address)
  vi.resetModules()
  const shared = await import('@/lib/shared-in')
  const bus = await import('@/lib/composer-insert')
  const { SharedInStrip } = await import('./SharedInStrip')
  const words: string[] = []
  const files: string[] = []
  bus.onComposerInsert(({ text, submit }) => {
    expect(submit).toBe(false)
    words.push(text)
  }, 'box')
  bus.onComposerAttach(
    (added) => files.push(...added.map(({ name }) => name)),
    'box',
  )
  await shared.loadSharedIn()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () =>
    root.render(
      <TooltipProvider>
        <SharedInStrip conversationId="chat" composerId="box" />
      </TooltipProvider>,
    ),
  )
  return {
    words,
    files,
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
    send: (text: string, names: string[] = [], chat = 'chat') =>
      act(async () => {
        const attachments = names.map((name) => ({ name }))
        shared.sharedInSent(chat, { text, attachments })
        await new Promise((resolve) => setTimeout(resolve, 0))
      }),
  }
}

const picture = () => new File(['pixels'], 'screen.png', { type: 'image/png' })

describe('sharing into the console', () => {
  it('waits above the message box and is added, never sent', async () => {
    const answer = await share({ text: 'Look at this', files: [picture()] })
    expect(answer?.status).toBe(303)
    expect(answer?.headers.get('location')).toBe(scope)

    const page = await openConsole()
    expect(page.rows()).toEqual(['screen.png · Look at this'])
    expect(page.words).toEqual([])
    await page.press('Add to message')
    expect(page.words).toEqual(['Look at this'])
    expect(page.files).toEqual(['screen.png'])
    expect(document.body.textContent).toContain('In your message')
  })

  it('is kept until a message with it was sent', async () => {
    await share({ text: 'Look', files: [picture()] })
    let page = await openConsole()
    await page.press('Add to message')
    // Another chat's message, and one it was taken out of, are not it.
    await page.send('Look', ['screen.png'], 'other')
    await page.send('Something else')
    await page.send('Look')
    expect(page.rows()).toHaveLength(1)

    page = await openConsole()
    expect(page.rows()).toHaveLength(1)
    await page.press('Add to message')
    await page.send('Hi. Look here', ['screen.png'])
    expect(page.rows()).toEqual([])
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
    expect(document.body.textContent).toContain('Share it again')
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
