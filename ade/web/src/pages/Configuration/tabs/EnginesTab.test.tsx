// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  __resetChecksForTests,
  CHECK_AGAIN_AFTER_MS,
} from '@/lib/engine-checks'
import { nameForEveryone } from '@/lib/engine-name'
import {
  checkEngine,
  type EngineCheck,
  reloadEngine,
  switchEngine,
} from '@/lib/engine-switch'
import {
  changeEngine,
  engineChoices,
  loadSavedEngines,
  noteConnectedEngine,
  noteGivenName,
  pinRawStores,
  removeSavedEngine,
  type SavedEngine,
  sayYes,
  upsertSavedEngine,
} from '@/lib/engines'
import { EnginesTab } from './EnginesTab'

const current = vi.hoisted(() => ({ id: 'home', keepsName: false }))

vi.mock('@/lib/engine-storage', async (original) => ({
  ...(await original<typeof import('@/lib/engine-storage')>()),
  bootEngineId: () => current.id,
}))
vi.mock('@/lib/engine-switch', async (original) => ({
  ...(await original<typeof import('@/lib/engine-switch')>()),
  checkEngine: vi.fn(),
  switchEngine: vi.fn(),
  reloadEngine: vi.fn(),
}))
vi.mock('@/lib/engine-name', async (original) => ({
  ...(await original<typeof import('@/lib/engine-name')>()),
  useKeepsName: () => current.keepsName,
  nameForEveryone: vi.fn(async (id: string, name: string) =>
    noteGivenName(id, name || null),
  ),
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    connection: { wsUrl: 'ws://localhost/ws' },
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => undefined
    },
  }),
}))

const studio: SavedEngine = {
  id: 'studio',
  name: 'Studio',
  url: 'ws://10.0.0.2:49134',
  token: 's3cret',
  addedAt: 1,
}
const rack: SavedEngine = {
  id: 'rack',
  name: 'Rack',
  url: 'ws://10.0.0.3:49134',
  addedAt: 2,
}

let host: HTMLDivElement
let root: Root
const onClose = vi.fn()
let answer: Record<string, EngineCheck>

const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 5))
  })
async function render() {
  act(() =>
    root.render(
      <TooltipProvider>
        <EnginesTab onClose={onClose} />
      </TooltipProvider>,
    ),
  )
  await settle()
}
const row = (id: string) => {
  const found = host.querySelector<HTMLElement>(`[data-engine="${id}"]`)
  if (!found) throw new Error(`no row ${id}`)
  return found
}
const state = (id: string) =>
  row(id).querySelector('[data-engine-state]')?.textContent
const named = (name: string, within: ParentNode = document) => {
  const found = [
    ...within.querySelectorAll<HTMLElement>(
      'button, [role="menuitem"], [role="switch"]',
    ),
  ].find(
    (e) =>
      e.getAttribute('aria-label') === name || e.textContent?.trim() === name,
  )
  if (!found) throw new Error(`nothing named ${name}`)
  return found
}
async function press(name: string, within?: ParentNode) {
  await act(async () => named(name, within).click())
  await settle()
}
async function type(label: string, value: string) {
  const id = [...document.querySelectorAll('label')].find(
    (l) => l.textContent === label,
  )?.htmlFor
  const input = document.getElementById(id ?? '') as HTMLInputElement
  await act(async () => {
    Object.getOwnPropertyDescriptor(
      HTMLInputElement.prototype,
      'value',
    )?.set?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
  return input
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  // jsdom lays nothing out: the map has no width and draws no engine.
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      disconnect() {}
    },
  )
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ engine_url: 'ws://127.0.0.1:49134' })),
  )
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  __resetChecksForTests()
  current.id = 'home'
  current.keepsName = false
  answer = {}
  vi.mocked(checkEngine)
    .mockReset()
    .mockImplementation(
      async (target) =>
        answer[typeof target === 'string' ? target : target.url] ?? {
          ok: true,
          workers: 1,
        },
    )
  vi.mocked(switchEngine).mockReset()
  vi.mocked(reloadEngine).mockReset()
  onClose.mockReset()
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
})

it('lists every engine with its state, and never checks the one in use', async () => {
  upsertSavedEngine(studio)
  upsertSavedEngine(rack)
  answer[rack.url] = {
    ok: false,
    reason: 'unreachable',
    message: 'Unable to reach it.',
  }
  await render()
  expect(row('home').textContent).toContain('This tab')
  expect(state('home')).toBe('Connected')
  expect(state('studio')).toBe('Reachable')
  expect(state('rack')).toBe('Not answering')
  expect(row('rack').textContent).toContain('Unable to reach it.')
  expect(checkEngine).toHaveBeenCalledTimes(2)
  expect(
    vi.mocked(checkEngine).mock.calls.map(([target]) => target),
  ).not.toContain('home')
  expect(document.documentElement.outerHTML).not.toContain('s3cret')

  delete answer[rack.url]
  await press('Try again', row('rack'))
  expect(state('rack')).toBe('Reachable')
  expect(host.querySelector('.sr-only[role="status"]')?.textContent).toBe(
    'Rack: Reachable',
  )
})

it('says what an engine is for while there is only one', async () => {
  await render()
  expect(host.textContent).toContain('No other engine yet')
  expect(checkEngine).not.toHaveBeenCalled()
})

it('opens an engine over the workspace', async () => {
  upsertSavedEngine(studio)
  await render()
  await press('Open Studio')
  expect(onClose).toHaveBeenCalled()
  expect(switchEngine).toHaveBeenCalledWith(
    expect.objectContaining({ id: 'studio' }),
  )
})

it('switches an engine off, and leaves it alone then', async () => {
  upsertSavedEngine(studio)
  await render()
  await press('Use Studio')
  expect(loadSavedEngines()[0].off).toBe(true)
  expect(state('studio')).toBe('Switched off')
  expect(() => named('Open Studio')).toThrow()
  const before = vi.mocked(checkEngine).mock.calls.length
  await act(async () => window.dispatchEvent(new Event('focus')))
  expect(checkEngine).toHaveBeenCalledTimes(before)
  await press('Use Studio')
  expect(state('studio')).toBe('Reachable')
})

it('can’t switch off the engine this tab is on', async () => {
  upsertSavedEngine(studio)
  current.id = 'studio'
  noteConnectedEngine(studio)
  await render()
  expect(state('studio')).toBe('Connected')
  expect(checkEngine).toHaveBeenCalledWith('home', expect.anything(), {
    withName: true,
  })
  expect(checkEngine).toHaveBeenCalledTimes(1)
  await press('Use Studio, this tab is on it')
  expect(loadSavedEngines()[0].off).toBeUndefined()
  // Switched off in another tab: it can go on again here.
  await act(async () => void changeEngine('studio', { off: true }))
  expect(loadSavedEngines()[0].off).toBe(true)
  await press('Use Studio')
  expect(loadSavedEngines()[0].off).toBeUndefined()
})

it('changes the token of an engine that closed the connection', async () => {
  upsertSavedEngine(studio)
  answer[studio.url] = { ok: false, reason: 'closed', message: 'Closed.' }
  await render()
  expect(state('studio')).toBe('Closed the connection')
  await press('Change access token')
  const token = await type('Access token', 'n3w')
  expect(token.type).toBe('password')
  await press('Save')
  expect(loadSavedEngines()[0]).toEqual({ ...studio, token: 'n3w' })
})

it('empties the token when the address becomes another one', async () => {
  upsertSavedEngine(studio)
  answer[studio.url] = { ok: false, reason: 'unreachable', message: 'Gone.' }
  await render()
  await press('Edit address')
  const token = await type('Access token', 'typed')
  // The same one, written another way.
  await type('Address', 'http://10.0.0.2:49134/')
  expect(token.value).toBe('typed')
  await type('Address', 'ws://10.0.0.2:49134/engine')
  expect(token.value).toBe('')
  await type('Access token', 'typed')
  await type('Address', 'ws://10.0.0.9:49134')
  expect(token.value).toBe('')
  expect(document.body.textContent).toContain(
    'The saved token isn’t used for another address.',
  )
  await press('Save')
  const { token: _gone, ...rest } = studio
  expect(loadSavedEngines()[0]).toEqual({
    ...rest,
    url: 'ws://10.0.0.9:49134',
  })
  // Checked as it is now.
  expect(checkEngine).toHaveBeenLastCalledWith(
    expect.not.objectContaining({ token: expect.anything() }),
    expect.anything(),
    { withName: true },
  )
  expect(state('studio')).toBe('Reachable')
})

it('edits the engine in use only once it answers', async () => {
  upsertSavedEngine(studio)
  current.id = 'studio'
  noteConnectedEngine(studio)
  await render()
  await press('More actions for Studio')
  await press('Edit address…')
  await type('Address', 'ws://10.0.0.9:49134')
  answer['ws://10.0.0.9:49134'] = {
    ok: false,
    reason: 'unreachable',
    message: 'Nobody there.',
  }
  await press('Save and reload')
  expect(document.body.textContent).toContain('Nobody there.')
  expect(loadSavedEngines()[0]).toEqual(studio)
  expect(reloadEngine).not.toHaveBeenCalled()
  answer['ws://10.0.0.9:49134'] = { ok: true, workers: 1, namespace: 'acme' }
  await press('Save and reload')
  expect(loadSavedEngines()[0]).toMatchObject({
    url: 'ws://10.0.0.9:49134',
    namespace: 'acme',
  })
  // Another server: the switch asks before the tab goes there.
  expect(reloadEngine).not.toHaveBeenCalled()
  expect(onClose).toHaveBeenCalled()
  expect(switchEngine).toHaveBeenCalledWith(
    expect.objectContaining({ id: 'studio', address: '10.0.0.9:49134' }),
  )
})

it('says that this tab is still where the engine was before an edit', async () => {
  upsertSavedEngine(studio)
  current.id = 'studio'
  noteConnectedEngine(studio)
  await render()
  await act(
    async () => void upsertSavedEngine({ ...studio, url: 'ws://10.0.0.9:1' }),
  )
  expect(state('studio')).toBe('Changed')
  await act(async () => void upsertSavedEngine(studio))
  expect(state('studio')).toBe('Connected')
  // A new token counts too, and isn't shown.
  await act(async () => void upsertSavedEngine({ ...studio, token: 'n3w-one' }))
  expect(state('studio')).toBe('Changed')
  expect(document.documentElement.outerHTML).not.toContain('n3w-one')
  await act(
    async () =>
      void upsertSavedEngine({
        ...studio,
        namespace: 'acme',
      }),
  )
  // The person said yes to this address when the tab went there.
  sayYes(studio)
  await press('Reload', row('studio'))
  expect(reloadEngine).toHaveBeenCalledWith('Studio')
  await act(
    async () =>
      void upsertSavedEngine({
        ...studio,
        url: 'ws://10.0.0.9:1',
      }),
  )
  await press('Reload', row('studio'))
  expect(reloadEngine).toHaveBeenCalledTimes(1)
  expect(switchEngine).toHaveBeenCalledTimes(1)
})

it('brings nothing back that another tab changed during a check', async () => {
  upsertSavedEngine(studio)
  current.id = 'studio'
  noteConnectedEngine(studio)
  await render()
  let done = (_: EngineCheck) => {}
  vi.mocked(checkEngine).mockImplementation(
    () =>
      new Promise((resolve) => {
        done = resolve
      }),
  )
  const start = async () => {
    await press('More actions for Studio')
    await press('Edit address…')
    await type('Namespace', 'acme')
    await press('Save and reload')
  }
  await start()
  await act(async () => void changeEngine('studio', { name: 'New name' }))
  await act(async () => done({ ok: true, workers: 1 }))
  await settle()
  expect(loadSavedEngines()[0]).toMatchObject({
    name: 'New name',
    namespace: 'acme',
  })
  upsertSavedEngine(studio)
  await settle()
  await start()
  await act(async () => void removeSavedEngine('studio'))
  await act(async () => done({ ok: true, workers: 1 }))
  await settle()
  expect(loadSavedEngines()).toEqual([])
  expect(document.body.textContent).toContain('removed in another tab')
})

it('saves nothing once the person has left', async () => {
  upsertSavedEngine(studio)
  current.id = 'studio'
  noteConnectedEngine(studio)
  await render()
  await press('More actions for Studio')
  await press('Edit address…')
  await type('Namespace', 'acme')
  let done = (_: EngineCheck) => {}
  vi.mocked(checkEngine).mockImplementation(
    () =>
      new Promise((resolve) => {
        done = resolve
      }),
  )
  await press('Save and reload')
  act(() => root.unmount())
  done({ ok: true, workers: 1 })
  await settle()
  expect(loadSavedEngines()).toEqual([studio])
  expect(reloadEngine).not.toHaveBeenCalled()
  root = createRoot(host)
})

it('asks again when the page is opened later, but not for a rename', async () => {
  upsertSavedEngine(studio)
  await render()
  expect(state('studio')).toBe('Reachable')
  act(() => root.unmount())
  root = createRoot(host)
  answer[studio.url] = { ok: false, reason: 'unreachable', message: 'Gone.' }
  const later = Date.now() + CHECK_AGAIN_AFTER_MS + 1
  const now = vi.spyOn(Date, 'now').mockReturnValue(later)
  await render()
  expect(state('studio')).toBe('Not answering')
  now.mockReturnValue(later * 2)
  const before = vi.mocked(checkEngine).mock.calls.length
  await act(async () => void changeEngine('studio', { name: 'Renamed' }))
  await settle()
  expect(checkEngine).toHaveBeenCalledTimes(before)
  now.mockRestore()
})

it('says so when the engine in use left the list', async () => {
  upsertSavedEngine(studio)
  current.id = 'studio'
  noteConnectedEngine(studio)
  await render()
  await act(async () => void removeSavedEngine('studio'))
  expect(host.textContent).toContain('This tab is still on Studio')
})

it('renames the home engine', async () => {
  await render()
  await press('More actions for This ADE’s engine')
  await press('Rename…')
  await type('Name', 'Studio')
  await press('Save')
  expect(engineChoices()[0].name).toBe('Studio')
  expect(row('home').textContent).toContain('Studio')
})

it('says when the browser keeps nothing', async () => {
  upsertSavedEngine(studio)
  await render()
  const refuse = {
    getItem: (key: string) => localStorage.getItem(key),
    setItem: () => {
      throw new DOMException('full', 'QuotaExceededError')
    },
  } as unknown as Storage
  pinRawStores(refuse, sessionStorage)
  await press('Pin Studio')
  expect(host.querySelector('[role="alert"]')?.textContent).toMatch(
    /^Not saved/,
  )
})

it('shows the name an engine gives itself once it was checked', async () => {
  upsertSavedEngine({ ...studio, name: '10.0.0.2' })
  answer[studio.url] = { ok: true, workers: 1, name: 'Big server' }
  await render()
  expect(row('studio').textContent).toContain('Big server')
})

it('names the engine this page is on for every device, or for this browser', async () => {
  current.keepsName = true
  changeEngine('home', { name: 'Mine' })
  await render()
  const rename = async (from: string, name: string) => {
    await press(`More actions for ${from}`)
    await press('Rename…')
    await type('Name', name)
  }
  await rename('Mine', 'Server')
  await press('Save')
  expect(nameForEveryone).toHaveBeenCalledWith('home', 'Server')
  // This browser's own name for it is gone, so it follows the engine.
  expect(engineChoices()[0]).toMatchObject({ name: 'Server', given: true })
  await rename('Server', 'Desk')
  await act(async () =>
    document
      .querySelector<HTMLElement>('[role="dialog"] [role="switch"]')
      ?.click(),
  )
  await press('Save')
  expect(nameForEveryone).toHaveBeenCalledTimes(1)
  expect(engineChoices()[0]).toMatchObject({ name: 'Desk' })
})
