import type { ReactElement } from 'react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { OpenInBrowser } from '../function-call-message/open-in-browser'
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
