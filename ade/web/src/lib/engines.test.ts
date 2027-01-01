// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { enginePrefix, scopedStorage, storageKeys } from './engine-storage'
import {
  activeEngineId,
  activeSavedEngine,
  defaultEngineName,
  engineChoices,
  engineKind,
  engineSocketUrl,
  HOME_ENGINE_ID,
  loadSavedEngines,
  markArriving,
  mixedContentError,
  parseEngineAddress,
  pinRawStores,
  redactEngineUrl,
  removeSavedEngine,
  setActiveEngine,
  setEngineTrust,
  takeArriving,
  upsertSavedEngine,
} from './engines'

const cloud = {
  id: 'engine-cloud',
  name: 'Staging',
  url: 'wss://acme.iii.cloud/_iii/ws',
  token: 's3cret',
  addedAt: 1,
}
const local = {
  id: 'engine-local',
  name: 'Local engine 49241',
  url: 'ws://127.0.0.1:49241',
  namespace: 'pn-engine',
  addedAt: 2,
}

beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
})
afterEach(() => {
  localStorage.clear()
  sessionStorage.clear()
})

describe('engine addresses', () => {
  it('reads an address the way a person types it', () => {
    expect(parseEngineAddress('127.0.0.1')).toMatchObject({
      ok: true,
      url: 'ws://127.0.0.1:49134',
    })
    expect(parseEngineAddress('  localhost:49241 ')).toMatchObject({
      url: 'ws://localhost:49241',
    })
    expect(parseEngineAddress('https://acme.iii.cloud/_iii/ws')).toMatchObject({
      url: 'wss://acme.iii.cloud/_iii/ws',
    })
    expect(parseEngineAddress('ws://[::1]:49134')).toMatchObject({
      ok: true,
      host: '::1',
    })
    expect(parseEngineAddress('ws://h:1/?tenant=a#x')).toMatchObject({
      url: 'ws://h:1/?tenant=a',
    })
    // A typed :80 is the person's port, not "no port".
    expect(parseEngineAddress('localhost:80')).toMatchObject({
      url: 'ws://localhost',
    })
    expect(parseEngineAddress('[::1]:80')).toMatchObject({ ok: true })
  })

  it('refuses what cannot be an engine', () => {
    expect(parseEngineAddress('').ok).toBe(false)
    expect(parseEngineAddress('ftp://host').ok).toBe(false)
    expect(parseEngineAddress('ws://user:pw@host:1').ok).toBe(false)
    expect(parseEngineAddress('ws://').ok).toBe(false)
  })

  it('tells local, remote and cloud apart', () => {
    expect(engineKind('ws://127.0.0.1:49134')).toBe('local')
    expect(engineKind('ws://localhost:1')).toBe('local')
    expect(engineKind('ws://[::1]:1')).toBe('local')
    expect(engineKind('wss://acme.iii.cloud/_iii/ws')).toBe('cloud')
    expect(engineKind('ws://192.168.0.11:49134')).toBe('remote')
    expect(defaultEngineName('ws://127.0.0.1:49241')).toBe('Local engine 49241')
    expect(defaultEngineName('wss://acme.iii.cloud/_iii/ws')).toBe(
      'acme.iii.cloud',
    )
  })

  it('blocks insecure remote sockets from an HTTPS page only', () => {
    expect(mixedContentError('ws://10.0.0.2:49134', 'https:')).toMatch(/wss/)
    expect(mixedContentError('ws://127.0.0.1:49134', 'https:')).toBeNull()
    expect(mixedContentError('wss://acme.iii.cloud', 'https:')).toBeNull()
    expect(mixedContentError('ws://10.0.0.2:49134', 'http:')).toBeNull()
  })

  it('sends the token as a query parameter and never shows it', () => {
    const url = engineSocketUrl(cloud)
    expect(new URL(url).searchParams.get('token')).toBe('s3cret')
    expect(redactEngineUrl(url)).not.toContain('s3cret')
    expect(engineSocketUrl(local)).toBe(local.url)
  })
})

describe('saved engines', () => {
  it('keeps a list, home first and never stored', () => {
    upsertSavedEngine(cloud)
    upsertSavedEngine(local)
    upsertSavedEngine({ ...cloud, name: 'Staging 2' })
    expect(loadSavedEngines().map((e) => e.name)).toEqual([
      'Staging 2',
      'Local engine 49241',
    ])
    const choices = engineChoices('ws://127.0.0.1:49134')
    expect(choices.map((c) => [c.id, c.kind])).toEqual([
      [HOME_ENGINE_ID, 'local'],
      ['engine-cloud', 'cloud'],
      ['engine-local', 'local'],
    ])
    expect(choices[0].address).toBe('127.0.0.1:49134')
  })

  it('ignores a corrupt list', () => {
    localStorage.setItem('iii-engines', '{not json')
    expect(loadSavedEngines()).toEqual([])
    localStorage.setItem(
      'iii-engines',
      JSON.stringify({ engines: [{ id: 'home', name: 'x', url: 'ws://h:1' }] }),
    )
    expect(loadSavedEngines()).toEqual([])
  })

  it('trusts no engine saved before the choice existed, then only the one chosen', () => {
    localStorage.setItem(
      'iii-engines',
      JSON.stringify({
        engines: [
          cloud,
          { ...local, trusted: 'true' },
          { ...local, id: 'engine-c', trusted: 1 },
        ],
      }),
    )
    const trusted = () =>
      loadSavedEngines().flatMap((e) => (e.trusted ? [e.id] : []))
    expect(loadSavedEngines()).toHaveLength(3)
    expect(trusted()).toEqual([])

    expect(setEngineTrust(local.id, true)).toBe(true)
    expect(trusted()).toEqual([local.id])
    expect(loadSavedEngines()[0]).toEqual(cloud)
    expect(setEngineTrust(local.id, false)).toBe(true)
    expect(trusted()).toEqual([])
    expect(loadSavedEngines()[1]).toEqual(local)
  })

  it('says when a choice to trust was not kept', () => {
    upsertSavedEngine(local)
    expect(setEngineTrust('engine-gone', true)).toBe(false)
    expect(loadSavedEngines()).toEqual([local])

    const refused = Object.create(localStorage, {
      getItem: { value: (key: string) => localStorage.getItem(key) },
      setItem: {
        value: () => {
          throw new Error('full')
        },
      },
    }) as Storage
    pinRawStores(refused, sessionStorage)
    expect(setEngineTrust(local.id, true)).toBe(false)
    expect(loadSavedEngines()).toEqual([local])
  })

  it('opens a tab on its own choice, a new tab on the last, home otherwise', () => {
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    upsertSavedEngine(local)
    setActiveEngine(local.id)
    expect(activeEngineId()).toBe(local.id)
    expect(activeSavedEngine()?.url).toBe(local.url)
    // Another tab chose home: this tab stays where it is.
    localStorage.setItem('iii-engine-active', HOME_ENGINE_ID)
    expect(activeEngineId()).toBe(local.id)
    // A new tab (no tab choice) opens on the browser's last.
    sessionStorage.clear()
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
  })

  it('falls back to home when the active engine is removed', () => {
    upsertSavedEngine(local)
    setActiveEngine(local.id)
    removeSavedEngine(local.id)
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    expect(localStorage.getItem('iii-engine-active')).toBeNull()
  })

  it('says once where a switch is going', () => {
    markArriving('Staging')
    expect(takeArriving()).toBe('Staging')
    expect(takeArriving()).toBeNull()
  })
})

describe('per-engine storage', () => {
  it('keeps each engine’s keys apart and the person’s preferences shared', () => {
    const a = scopedStorage(localStorage, enginePrefix('a'))
    const b = scopedStorage(localStorage, enginePrefix('b'))
    localStorage.setItem('iii-chat-active', 'home-chat')
    a.setItem('iii-chat-active', 'a-chat')
    b.setItem('iii-chat-active', 'b-chat')
    expect(localStorage.getItem('iii-chat-active')).toBe('home-chat')
    expect(a.getItem('iii-chat-active')).toBe('a-chat')
    expect(b.getItem('iii-chat-active')).toBe('b-chat')

    a.setItem('iii-theme', 'dark')
    expect(b.getItem('iii-theme')).toBe('dark')
    expect(localStorage.getItem('iii-theme')).toBe('dark')

    // Enumeration and clear() see only the engine's own and the shared keys.
    expect([...Array(a.length).keys()].map((i) => a.key(i)).sort()).toEqual([
      'iii-chat-active',
      'iii-theme',
    ])
    expect(storageKeys(a).sort()).toEqual(['iii-chat-active', 'iii-theme'])
    a.clear()
    expect(a.getItem('iii-chat-active')).toBeNull()
    expect(b.getItem('iii-chat-active')).toBe('b-chat')
    expect(localStorage.getItem('iii-theme')).toBe('dark')
  })
})

describe('iii Cloud computers', () => {
  beforeEach(() => {
    localStorage.clear()
    sessionStorage.clear()
  })

  const computer = {
    id: 'engine-computer',
    name: 'ada-dev',
    url: 'wss://ada-dev.iii.cloud/_iii/ws',
    cloud: { team: 'team-1', computer: 'c-1' },
    addedAt: 3,
  }

  it('keeps the computer it opens, and opens it through this ADE', () => {
    upsertSavedEngine(computer)
    const [saved] = loadSavedEngines()
    expect(saved.cloud).toEqual({ team: 'team-1', computer: 'c-1' })
    const url = new URL(engineSocketUrl(saved))
    expect(url.origin.replace(/^ws/, 'http')).toBe(window.location.origin)
    expect(url.pathname).toMatch(/\/cloud\/teams\/team-1\/computers\/c-1\/ws$/)
    expect(engineChoices().find((c) => c.id === computer.id)?.kind).toBe(
      'cloud',
    )
  })

  it('drops a computer without its team or id', () => {
    localStorage.setItem(
      'iii-engines',
      JSON.stringify({ engines: [{ ...computer, cloud: { team: 'team-1' } }] }),
    )
    expect(loadSavedEngines()).toEqual([])
  })

  it('calls only iii Cloud hosts cloud', () => {
    expect(engineKind('wss://acme.iii.dev/_iii/ws')).toBe('remote')
  })
})
