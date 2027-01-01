import type { ReactElement } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { OpenInBrowser } from '../function-call-message/open-in-browser'
import { resetChatPaths } from '../lib/chat-paths'
import { openRequested, panelRequest, resetOpenings } from './panel-request'

vi.mock('@iii-dev/console-ui', () => ({ Button: 'button' }))
vi.mock('react', async (original) => ({
  ...(await original<typeof import('react')>()),
  useState: (value: unknown) => [value, () => {}],
}))

const press = (host: unknown) =>
  (
    OpenInBrowser({ host: host as never, url: 'https://pears.example/' }) as ReactElement<{
      onClick: () => void
    }>
  ).props.onClick()

describe('"Open in browser" in a transcript', () => {
  it('leaves the tab to the page, which knows its own chat', () => {
    const iii = { call: vi.fn(async () => null) }
    const open = vi.fn()
    press({ iii, panels: { open } })
    expect(iii.call).not.toHaveBeenCalled()
    const [{ pageId, context }] = open.mock.calls[0]
    expect(pageId).toBe('browser')
    expect(panelRequest(context)).toEqual({
      open: { incognito: false, url: 'https://pears.example/' },
    })
  })

  it('opens the tab itself on a console without panels', () => {
    const iii = { call: vi.fn(async () => null) }
    press({ iii })
    expect(iii.call).toHaveBeenCalledWith('browser::sessions::start', {
      url: 'https://pears.example/',
      by: 'person',
    })
  })
})

describe('what a caller asks of the page', () => {
  it('reads the requests and nothing else', () => {
    expect(panelRequest({ sessionId: 'b1' })).toEqual({ sessionId: 'b1' })
    expect(panelRequest({ type: 'saved-set', key: 'k' })).toEqual({ savedSet: 'k' })
    expect(panelRequest({ type: 'new-tab', incognito: true })).toEqual({
      open: { incognito: true },
    })
    expect(panelRequest({ type: 'new-tab', url: 'http://localhost:5173/', reuse: true })).toEqual({
      open: { incognito: false, url: 'http://localhost:5173/', reuse: true },
    })
    for (const other of [null, 'b1', ['b1'], {}, { sessionId: '' }])
      expect(panelRequest(other)).toEqual({})
  })
})

describe('a request for a tab', () => {
  beforeEach(() => resetOpenings())
  afterEach(() => {
    vi.restoreAllMocks()
    vi.unstubAllGlobals()
  })

  const PEARS = { incognito: false, url: 'https://pears.example/' }
  const engine = () => {
    let count = 0
    const call = vi.fn(async (_: string, input: { url?: string }) => {
      count += 1
      return { session_id: `b${count}`, url: input.url ?? '', headless: true }
    })
    return { iii: { call } as never, call }
  }

  it('opens one, for the chat it came from, which every page on screen gets', async () => {
    const { iii, call } = engine()
    const event = { id: 3, conversationId: 'B' }
    // The page every chat shares follows A and is asked first.
    const shared = openRequested(iii, event, PEARS, 'A', false)
    const own = openRequested(iii, event, PEARS, 'B', false)
    expect((await shared)?.session_id).toBe('b1')
    expect((await own)?.session_id).toBe('b1')
    expect(call.mock.calls).toEqual([
      [
        'browser::sessions::start',
        { url: PEARS.url, preview: false, conversation_id: 'B', by: 'person' },
      ],
    ])
    // Handed out again later, to a page that comes back, and an older one.
    expect(openRequested(iii, event, PEARS, 'B', false)).toBeNull()
    expect(openRequested(iii, { id: 2 }, PEARS, 'B', false)).toBeNull()
    expect((await openRequested(iii, { id: 4 }, PEARS, 'B', false))?.session_id).toBe('b2')
  })

  it('reaches a page that comes on screen right after the answer, once', async () => {
    vi.useFakeTimers()
    const { iii, call } = engine()
    const event = { id: 1, conversationId: 'B' }
    await openRequested(iii, event, PEARS, 'A', false, 'shared')
    const late = () => openRequested(iii, event, PEARS, 'B', false, 'own')
    expect((await late())?.session_id).toBe('b1')
    expect(late()).toBeNull()
    // Much later it is an old request, whoever is given it.
    vi.advanceTimersByTime(6_000)
    expect(openRequested(iii, event, PEARS, 'B', false, 'another')).toBeNull()
    expect(call).toHaveBeenCalledOnce()
    vi.useRealTimers()
  })

  it("is for the page's chat on a console that names none", async () => {
    const { iii, call } = engine()
    await openRequested(iii, { id: 1 }, { incognito: true }, 'A', false)
    expect(call.mock.calls[0][1]).toEqual({
      incognito: true,
      preview: false,
      conversation_id: 'A',
      by: 'person',
    })
  })

  it('is not opened again by the page script of an updated worker', async () => {
    const { iii, call } = engine()
    await openRequested(iii, { id: 1 }, PEARS, 'A', false)
    vi.resetModules()
    const updated = await import('./panel-request')
    expect(updated.openRequested).not.toBe(openRequested)
    expect(updated.openRequested(iii, { id: 1 }, PEARS, 'A', false)).toBeNull()
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('is not taken from the address again by a reload', () => {
    vi.spyOn(performance, 'getEntriesByType').mockReturnValue([{ type: 'reload' }] as never)
    const { iii, call } = engine()
    vi.stubGlobal('location', { hash: '#/worker/browser/browser?context=%7B%7D' })
    expect(openRequested(iii, { id: 1 }, PEARS, null, true)).toBeNull()
    expect(call).not.toHaveBeenCalled()
    expect(openRequested(iii, { id: 2 }, PEARS, null, true)).not.toBeNull()
  })

  it('is new after a reload whose address asks for nothing', () => {
    vi.spyOn(performance, 'getEntriesByType').mockReturnValue([{ type: 'reload' }] as never)
    vi.stubGlobal('location', { hash: '#/worker/browser/browser' })
    const { iii, call } = engine()
    expect(openRequested(iii, { id: 1 }, PEARS, null, true)).not.toBeNull()
    expect(call).toHaveBeenCalledOnce()
  })
})

describe('a link that is open already', () => {
  beforeEach(() => {
    resetOpenings()
    resetChatPaths()
  })

  const DEV = 'http://localhost:5173'
  const LINK = { incognito: false, url: DEV, reuse: true }
  const tab = (session_id: string, conversation_id: string | undefined, url: string) => ({
    session_id,
    conversation_id,
    url,
    headless: true,
    created_ms: 0,
    last_used_ms: 0,
    console_entries: 0,
  })
  const engine = (sessions: unknown[] | Error) => {
    const call = vi.fn(async (id: string, input: { session_id?: string }) => {
      if (id === 'browser::sessions::list') {
        if (sessions instanceof Error) throw sessions
        return { sessions }
      }
      if (id === 'session::get')
        return { meta: { metadata: input.session_id === 'side' ? { side_chat_of: 'A' } : {} } }
      return { session_id: 'new', url: DEV, headless: true }
    })
    const started = () => call.mock.calls.filter(([id]) => id === 'browser::sessions::start').length
    const went = () => call.mock.calls.filter(([id]) => id === 'browser::navigate').map(([, input]) => input)
    return { iii: { call } as never, started, went }
  }
  const lands = async (iii: never, conversationId: string | null) =>
    (await openRequested(iii, { id: 1, conversationId }, LINK, null, false))?.session_id

  it("brings this chat's tab to the front, also one opened by a part of the chat", async () => {
    for (const from of ['A', 'side']) {
      resetOpenings()
      const { iii, started } = engine([tab('other', 'B', `${DEV}/`), tab('mine', from, `${DEV}/`)])
      expect(await lands(iii, 'A')).toBe('mine')
      expect(started()).toBe(0)
    }
  })

  it("does not take the parent chat's tab for a side chat", async () => {
    const { iii, started } = engine([tab('parent', 'A', `${DEV}/`)])
    expect(await lands(iii, 'side')).toBe('new')
    expect(started()).toBe(1)
  })

  it('opens one when only another chat, or another page, is there', async () => {
    const { iii, started } = engine([
      tab('other', 'B', `${DEV}/`),
      tab('nobody', undefined, `${DEV}/`),
      tab('cart', 'A', `${DEV}/cart`),
      { ...tab('elsewhere', 'A', `${DEV}/`), other_localhost: true },
      { ...tab('private', 'A', `${DEV}/`), incognito: true },
    ])
    expect(await lands(iii, 'A')).toBe('new')
    expect(started()).toBe(1)
  })

  it('tries again in a tab whose page did not load, unless the worker does', async () => {
    const failed = { ...tab('mine', 'A', `${DEV}/`), unreachable: true }
    const gone = engine([{ ...failed, awaited: { url: DEV, trying: false } }])
    expect(await lands(gone.iii, 'A')).toBe('mine')
    expect(gone.went()).toEqual([{ session_id: 'mine', url: DEV, by: 'person' }])
    expect(gone.started()).toBe(0)

    resetOpenings()
    const waiting = engine([{ ...failed, awaited: { url: DEV, trying: true } }])
    expect(await lands(waiting.iii, 'A')).toBe('mine')
    expect(waiting.went()).toEqual([])
  })

  it('opens one when the list can’t be read', async () => {
    const { iii } = engine(new Error('timeout'))
    expect(await lands(iii, 'A')).toBe('new')
  })

  it('is opened once by a double click, whose first tab is still on its way', async () => {
    let answer = (_: unknown) => {}
    const call = vi.fn(async (id: string) => {
      if (id === 'browser::sessions::list') return { sessions: [tab('first', 'A', 'about:blank')] }
      if (id === 'session::get') return { meta: {} }
      return new Promise((resolve) => (answer = resolve))
    })
    const iii = { call } as never
    const started = () => call.mock.calls.filter(([id]) => id === 'browser::sessions::start').length
    const click = (id: number, link = LINK, conversationId = 'A') =>
      openRequested(iii, { id, conversationId }, link, null, false)
    const first = click(1)
    const second = click(2, { ...LINK, url: `${DEV}/` })
    await vi.waitFor(() => expect(started()).toBe(1))
    answer({ session_id: 'first', url: DEV, headless: true })
    expect((await first)?.session_id).toBe('first')
    expect((await second)?.session_id).toBe('first')
    expect(started()).toBe(1)
    // Another address, another chat, and later on are clicks of their own.
    click(3, { ...LINK, url: `${DEV}/cart` })
    click(4, LINK, 'B')
    await vi.waitFor(() => expect(started()).toBe(3))
  })

  it('brings an attached browser to the front only for a page it is on', async () => {
    const pears = 'https://pears.example/'
    const attached = { ...tab('attached', 'A', pears), other_localhost: true }
    const { iii } = engine([attached])
    const event = { id: 1, conversationId: 'A' }
    const there = await openRequested(iii, event, { ...LINK, url: pears }, null, false)
    expect(there?.session_id).toBe('attached')
  })

  it('opens one for all pages that ask at the same time', async () => {
    const { iii, started } = engine([])
    const event = { id: 1, conversationId: 'A' }
    const [first, second] = await Promise.all([
      openRequested(iii, event, LINK, 'A', false),
      openRequested(iii, event, LINK, 'A', false),
    ])
    expect(first?.session_id).toBe('new')
    expect(second?.session_id).toBe('new')
    expect(started()).toBe(1)
  })
})
