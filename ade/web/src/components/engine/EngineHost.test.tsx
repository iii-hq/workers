// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ENGINE_RELOAD_STUCK_MS } from '@/lib/engine-switch'
import {
  engineChoices,
  loadSavedEngines,
  pinRawStores,
  type SavedEngine,
  setActiveEngine,
  setEngineTrust,
  upsertSavedEngine,
} from '@/lib/engines'
import { setWorkerPagesOff } from '@/lib/ui-slots'
import { EngineHost } from './EngineHost'
import { engineUi } from './engine-ui'

// biome-ignore lint/suspicious/noExplicitAny: React's act flag
;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

// The engine this page booted on.
let bootId = 'home'
vi.mock('@/lib/engine-storage', async (original) => ({
  ...(await original<typeof import('@/lib/engine-storage')>()),
  bootEngineId: () => bootId,
}))

const engine: SavedEngine = {
  id: 'engine-b',
  name: 'Engine B',
  url: 'ws://127.0.0.1:49241',
  addedAt: 1,
}
const other: SavedEngine = { ...engine, id: 'engine-c', name: 'Engine C' }

let root: Root
const location = window.location
const reload = vi.fn()

const trusted = () =>
  loadSavedEngines().flatMap((e) => (e.trusted ? [e.id] : []))
const switches = () =>
  [...document.querySelectorAll<HTMLElement>('[role="switch"]')].map((s) => [
    s.getAttribute('aria-label'),
    s.getAttribute('aria-checked'),
  ])
const dialog = () => document.querySelector('[role="alertdialog"]')

async function press(label: string) {
  const found = [
    ...document.querySelectorAll<HTMLElement>('button, [role="switch"]'),
  ].find(
    (b) =>
      b.textContent?.trim() === label || b.getAttribute('aria-label') === label,
  )
  if (!found) throw new Error(`no ${label}: ${document.body.textContent}`)
  await act(async () => found.click())
}

async function open() {
  const host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  await act(async () => root.render(<EngineHost />))
  await act(async () => engineUi.openList())
}

beforeEach(() => {
  bootId = 'home'
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  upsertSavedEngine(engine)
  upsertSavedEngine(other)
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => new Response('{}')),
  )
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: { href: location.href, protocol: location.protocol, reload },
  })
})

afterEach(() => {
  act(() => {
    root.unmount()
    engineUi.reset()
  })
  document.body.replaceChildren()
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: location,
  })
  reload.mockReset()
  setWorkerPagesOff(false)
  vi.unstubAllGlobals()
})

describe('Trust this engine', () => {
  it('is off for each saved engine, and the home engine has none', async () => {
    await open()
    expect(switches()).toEqual([
      ['Trust this engine: Engine B', 'false'],
      ['Trust this engine: Engine C', 'false'],
    ])
  })

  it('names the engine as this browser does, with its address', async () => {
    const name = 'Local engine 49241'
    upsertSavedEngine({ ...engine, name, given: 'Engine C' })
    await open()
    await act(async () => engineUi.askTrust(engineChoices()[1]))
    expect(engineChoices()[1].name).toBe('Engine C')
    expect(dialog()?.textContent).toContain(`Trust ${name}?`)
    expect(dialog()?.textContent).toContain('ws://127.0.0.1:49241')
    expect(dialog()?.textContent).not.toContain('Engine C')
  })

  it('turns on only once the person confirms what it means', async () => {
    await open()
    await press('Trust this engine: Engine B')
    expect(trusted()).toEqual([])
    expect(dialog()?.textContent).toContain('Trust Engine B?')
    expect(dialog()?.textContent).toContain('act on this computer’s engine')
    expect(dialog()?.textContent).toContain(
      'addresses and access tokens of the other engines',
    )

    await press('Cancel')
    expect(trusted()).toEqual([])

    await press('Trust this engine: Engine B')
    await press('Trust engine')
    expect(trusted()).toEqual([engine.id])
    expect(switches()[0][1]).toBe('true')
    // This tab is on another engine: it has nothing to load again.
    expect(reload).not.toHaveBeenCalled()
  })

  it.each([
    { was: false, title: 'Trust Engine B?', confirm: 'Trust engine' },
    { was: true, title: 'Stop trusting Engine B?', confirm: 'Stop trusting' },
  ])('reloads a tab that is on the engine: $confirm', async (row) => {
    bootId = engine.id
    setActiveEngine(engine.id)
    setEngineTrust(engine.id, row.was)
    await open()
    await press('Trust this engine: Engine B')
    expect(dialog()?.textContent).toContain(row.title)
    expect(dialog()?.textContent).toContain('This tab reloads')
    await press(row.confirm)
    expect(trusted()).toEqual(row.was ? [] : [engine.id])
    expect(reload).toHaveBeenCalledTimes(1)
  })

  it('says so when the tab stays open, and offers to reload again', async () => {
    bootId = engine.id
    setEngineTrust(engine.id, true)
    await open()
    vi.useFakeTimers()
    try {
      await press('Trust this engine: Engine B')
      await press('Stop trusting')
      await act(async () => {
        await vi.advanceTimersByTimeAsync(ENGINE_RELOAD_STUCK_MS)
      })
    } finally {
      vi.useRealTimers()
    }
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toContain(
      'its pages keep running here',
    )
    await press('Retry stop trusting')
    expect(trusted()).toEqual([])
    expect(reload).toHaveBeenCalledTimes(2)
  })

  // The saved choice already changed since this tab loaded.
  it.each([
    {
      off: false,
      confirm: 'Trust engine',
      says: 'its pages keep running here',
    },
    { off: true, confirm: 'Stop trusting', says: 'its pages stay off here' },
  ])('says what this tab loaded when it stays open: $says', async (row) => {
    bootId = engine.id
    setWorkerPagesOff(row.off)
    setEngineTrust(engine.id, row.off)
    await open()
    vi.useFakeTimers()
    try {
      await press('Trust this engine: Engine B')
      await press(row.confirm)
      await act(async () => {
        await vi.advanceTimersByTimeAsync(ENGINE_RELOAD_STUCK_MS)
      })
    } finally {
      vi.useRealTimers()
    }
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toContain(
      row.says,
    )
  })

  it('says the choice was not saved, and leaves everything as it was', async () => {
    bootId = engine.id
    setEngineTrust(engine.id, true)
    await open()
    pinRawStores(
      {
        getItem: (key: string) => localStorage.getItem(key),
        setItem: () => {
          throw new Error('full')
        },
      } as unknown as Storage,
      sessionStorage,
    )
    await press('Trust this engine: Engine B')
    await press('Stop trusting')
    expect(dialog()?.querySelector('[role="alert"]')?.textContent).toContain(
      'Not saved',
    )
    expect(trusted()).toEqual([engine.id])
    expect(reload).not.toHaveBeenCalled()
  })
})
