/**
 * The engines this ADE can drive, as the iii app keeps them (its
 * `Env`: a name, an address, an optional namespace): a list in this
 * browser's storage and the one a tab is on.
 *
 * The engine the ADE worker serving this page runs on is always there and
 * never stored: it is `HOME_ENGINE_ID`, reached through the worker's own
 * `/ws` proxy, exactly as before the switcher existed. A saved engine is
 * reached straight from the browser, over its own WebSocket; an iii Cloud
 * computer through this ADE's worker, which adds the cloud session.
 *
 * Which engine a tab is on is read once, when the page boots: switching
 * saves the choice and reloads, so no socket, observer, query or module
 * state from one engine survives into the next.
 */

import { cloudSocketUrl } from './cloud'

/** The engine behind this ADE worker's `/ws`. */
export const HOME_ENGINE_ID = 'home'

/** The engine's own default port (the iii app's `Env.defaultPort`). */
export const DEFAULT_ENGINE_PORT = 49134

const LIST_KEY = 'iii-engines'
/** The engine a new tab opens on. */
const ACTIVE_KEY = 'iii-engine-active'
/** The engine this tab is on, so two tabs can drive two engines. */
const TAB_ACTIVE_KEY = 'iii-engine-active-tab'
/** Set right before a switch reloads the page: the next boot says where it is going. */
const ARRIVING_KEY = 'iii-engine-arriving'

export interface SavedEngine {
  id: string
  name: string
  /** `ws://` or `wss://`, with no access token in it. */
  url: string
  /**
   * The namespace this ADE joins. Unset: the one found when the engine was
   * added (where its harness runs), else the engine's `default`.
   */
  namespace?: string
  /**
   * Sent as the `token` query parameter: a browser cannot set headers on a
   * WebSocket, so this is how the engine's auth function sees it.
   */
  token?: string
  /**
   * An iii Cloud computer: opened through this ADE's worker with the cloud
   * session, never straight from the browser. `url` is its engine address.
   */
  cloud?: { team: string; computer: string }
  /**
   * The person lets this engine's worker pages run in this console (they get
   * the console's own rights). Unset, the console leaves them out.
   */
  trusted?: true
  addedAt: number
}

export type EngineKind = 'local' | 'remote' | 'cloud'

export interface EngineChoice {
  id: string
  name: string
  /** The address a person reads: no token, no trailing slash. */
  address: string
  kind: EngineKind
  /** `HOME_ENGINE_ID`: the ADE worker's own engine. */
  home: boolean
  saved?: SavedEngine
}

/** The storage this module reads, before any per-engine scoping. */
let store: () => Storage | undefined = () => {
  try {
    return globalThis.localStorage
  } catch {
    return undefined
  }
}
let tabStore: () => Storage | undefined = () => {
  try {
    return globalThis.sessionStorage
  } catch {
    return undefined
  }
}

/**
 * Pin the raw stores. `engine-storage` calls this before it scopes
 * `localStorage` per engine, so the list stays one list for every engine.
 */
export function pinRawStores(local: Storage, session: Storage): void {
  store = () => local
  tabStore = () => session
}

/** This browser's `localStorage` itself, under any per-engine scope. */
export function rawLocalStorage(): Storage | undefined {
  return store()
}

/** Keys that belong to the browser, not to an engine: never scoped. */
export const ENGINE_LIST_KEYS = [
  LIST_KEY,
  ACTIVE_KEY,
  TAB_ACTIVE_KEY,
  ARRIVING_KEY,
] as const

function read(storage: Storage | undefined, key: string): string | null {
  try {
    return storage?.getItem(key) ?? null
  } catch {
    return null
  }
}

/** Whether the write landed: private mode or a full quota can refuse it. */
function write(
  storage: Storage | undefined,
  key: string,
  value: string | null,
): boolean {
  if (!storage) return false
  try {
    if (value === null) storage.removeItem(key)
    else storage.setItem(key, value)
    return true
  } catch {
    return false
  }
}

function isSavedEngine(value: unknown): value is SavedEngine {
  if (typeof value !== 'object' || value === null) return false
  const v = value as Record<string, unknown>
  return (
    typeof v.id === 'string' &&
    v.id.length > 0 &&
    v.id !== HOME_ENGINE_ID &&
    typeof v.name === 'string' &&
    typeof v.url === 'string' &&
    parseEngineAddress(v.url).ok &&
    (v.cloud === undefined || isCloudRef(v.cloud))
  )
}

function isCloudRef(value: unknown): value is SavedEngine['cloud'] {
  if (typeof value !== 'object' || value === null) return false
  const v = value as Record<string, unknown>
  return (
    typeof v.team === 'string' &&
    v.team.length > 0 &&
    typeof v.computer === 'string' &&
    v.computer.length > 0
  )
}

let homeEngineAddress: string | undefined

/** What the ADE worker reports on `/runtime`: the engine behind its `/ws`,
 * which can be on another machine than the worker. */
export function setHomeEngineAddress(url: string | undefined): void {
  homeEngineAddress = url
}

/** The engine this page connected to. It stays that when the engine is
 * renamed, changed or removed in another tab. Undefined before it connects. */
let connected: SavedEngine | null | undefined
export function setConnectedEngine(engine: SavedEngine | null | undefined) {
  connected = engine
}

/** Whether it was removed in another tab, and what was said about it with it. */
export function connectedEngineIsGone(): boolean {
  const id = connected?.id
  return id !== undefined && !loadSavedEngines().some((e) => e.id === id)
}

/** The saved engine of this page; `undefined` on the home engine. */
export function connectedSavedEngine(): SavedEngine | undefined {
  return connected === undefined
    ? activeSavedEngine()
    : (connected ?? undefined)
}

/** Undefined before `/runtime` answers, and from an older ADE worker. */
export function getHomeEngineAddress(): string | undefined {
  return homeEngineAddress
}

export function loadSavedEngines(): SavedEngine[] {
  const raw = read(store(), LIST_KEY)
  if (!raw) return []
  try {
    const parsed: unknown = JSON.parse(raw)
    const list = Array.isArray(parsed)
      ? parsed
      : (parsed as { engines?: unknown })?.engines
    if (!Array.isArray(list)) return []
    return list.filter(isSavedEngine).map((engine) => ({
      id: engine.id,
      name: engine.name,
      url: engine.url,
      ...(typeof engine.namespace === 'string' && engine.namespace
        ? { namespace: engine.namespace }
        : {}),
      ...(typeof engine.token === 'string' && engine.token
        ? { token: engine.token }
        : {}),
      ...(engine.cloud
        ? {
            cloud: { team: engine.cloud.team, computer: engine.cloud.computer },
          }
        : {}),
      ...(engine.trusted === true ? { trusted: true } : {}),
      addedAt: typeof engine.addedAt === 'number' ? engine.addedAt : 0,
    }))
  } catch {
    return []
  }
}

function saveList(list: SavedEngine[]): boolean {
  const saved = write(store(), LIST_KEY, JSON.stringify({ engines: list }))
  notify()
  return saved
}

export function upsertSavedEngine(engine: SavedEngine): void {
  const list = loadSavedEngines()
  const at = list.findIndex((e) => e.id === engine.id)
  if (at === -1) list.push(engine)
  else list[at] = engine
  saveList(list)
}

/**
 * Keep the person's answer to "Trust this engine", which only the dialog in
 * `EngineHost` asks. `false` when nothing was kept: the engine is gone from
 * the list, or the browser refused the write.
 */
export function setEngineTrust(id: string, trusted: boolean): boolean {
  const list = loadSavedEngines()
  const engine = list.find((e) => e.id === id)
  if (!engine) return false
  engine.trusted = trusted ? true : undefined
  return saveList(list)
}

/**
 * Forget an engine. A new tab that would have opened on it opens on the
 * home engine instead; this tab's choice is the caller's to change.
 */
export function removeSavedEngine(id: string): void {
  saveList(loadSavedEngines().filter((e) => e.id !== id))
  if (read(store(), ACTIVE_KEY) === id) write(store(), ACTIVE_KEY, null)
}

export function newEngineId(): string {
  const random =
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
  return `engine-${random}`
}

/** The id this tab is on: its own choice, else the browser's, else home. */
export function activeEngineId(): string {
  const id = read(tabStore(), TAB_ACTIVE_KEY) ?? read(store(), ACTIVE_KEY)
  if (!id || id === HOME_ENGINE_ID) return HOME_ENGINE_ID
  // A removed engine falls back to home rather than to a dead address.
  return loadSavedEngines().some((e) => e.id === id) ? id : HOME_ENGINE_ID
}

/** The saved engine this tab is on; `undefined` on the home engine. */
export function activeSavedEngine(): SavedEngine | undefined {
  const id = activeEngineId()
  if (id === HOME_ENGINE_ID) return undefined
  return loadSavedEngines().find((e) => e.id === id)
}

/**
 * Make `id` this tab's engine, and the one new tabs open on. Takes effect on
 * reload. `false` when this tab's choice couldn't be saved: a reload would
 * land on the old engine, so the caller must not report a switch.
 */
export function setActiveEngine(id: string): boolean {
  const tab = write(tabStore(), TAB_ACTIVE_KEY, id)
  // New tabs following along is a nicety; this tab's choice is the switch.
  write(store(), ACTIVE_KEY, id)
  return tab
}

/**
 * Pin the engine this tab booted on, so another tab's later pick (the
 * browser default) can't move this one on reload. The default is left alone.
 */
export function pinTabEngine(id: string): void {
  if (read(tabStore(), TAB_ACTIVE_KEY) !== id)
    write(tabStore(), TAB_ACTIVE_KEY, id)
}

/** What the next page load should say while it connects. */
export function markArriving(name: string): void {
  write(tabStore(), ARRIVING_KEY, name)
}

/** Read once: the engine name a switch reloaded this page onto. */
export function takeArriving(): string | null {
  const name = read(tabStore(), ARRIVING_KEY)
  if (name !== null) write(tabStore(), ARRIVING_KEY, null)
  return name
}

/**
 * Every engine to offer, home first, then the saved ones in the order they
 * were added. `homeAddress` names the home engine when the ADE worker
 * reported it.
 */
export function engineChoices(homeAddress?: string): EngineChoice[] {
  const home: EngineChoice = {
    id: HOME_ENGINE_ID,
    name: 'This ADE’s engine',
    address: homeAddress ? displayAddress(homeAddress) : 'Through this ADE',
    kind: homeAddress ? engineKind(homeAddress) : 'local',
    home: true,
  }
  return [
    home,
    ...loadSavedEngines().map((saved) => ({
      id: saved.id,
      name: saved.name,
      address: displayAddress(saved.url),
      kind: savedEngineKind(saved),
      home: false,
      saved,
    })),
  ]
}

// ── addresses ─────────────────────────────────────────────────────────────

export type ParsedAddress =
  | { ok: true; url: string; host: string }
  | { ok: false; error: string }

const LOOPBACK = /^(127\.\d+\.\d+\.\d+|localhost|::1|0\.0\.0\.0)$/i

function bareHost(hostname: string): string {
  return hostname.replace(/^\[|\]$/g, '')
}

/**
 * An engine address as a person types it: `ws://` or `wss://`; `http://`
 * and `https://` mean the same engine's WebSocket; a bare `host` or
 * `host:port` is `ws://` on the engine's default port. A query is kept (an
 * auth function may read it); a fragment is not.
 */
export function parseEngineAddress(input: string): ParsedAddress {
  const text = input.trim()
  if (!text) return { ok: false, error: 'Enter the engine’s address.' }
  const withScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(text)
    ? text
    : `ws://${text}`
  let url: URL
  try {
    url = new URL(withScheme)
  } catch {
    return { ok: false, error: 'This isn’t a valid address.' }
  }
  const scheme = url.protocol.toLowerCase()
  if (scheme === 'http:') url.protocol = 'ws:'
  else if (scheme === 'https:') url.protocol = 'wss:'
  else if (scheme !== 'ws:' && scheme !== 'wss:') {
    return {
      ok: false,
      error: 'Use a ws:// or wss:// address, as the engine gives it.',
    }
  }
  if (!url.hostname) return { ok: false, error: 'The address needs a host.' }
  if (url.username || url.password) {
    return {
      ok: false,
      error: 'Put a password in Access token, not in the address.',
    }
  }
  url.hash = ''
  // A bare host with no port: the engine's own port, as in the iii app. An
  // explicit `:80` reads as no port once parsed, so look at what was typed.
  const typedPort = /^(\[[^\]]*\]|[^/?#:[\]]+):\d+(?:[/?#]|$)/.test(text)
  if (!url.port && !typedPort && !/^[a-z]+:\/\//i.test(text)) {
    url.port = String(DEFAULT_ENGINE_PORT)
  }
  let href = url.href
  if (url.pathname === '/' && !url.search) href = href.replace(/\/$/, '')
  return { ok: true, url: href, host: bareHost(url.hostname) }
}

/**
 * Whether this page may open `url`: a page served over HTTPS may only open
 * `wss://`, or `ws://` to this machine (browsers treat loopback as secure).
 */
export function mixedContentError(
  url: string,
  pageProtocol: string = typeof window === 'undefined'
    ? 'http:'
    : window.location.protocol,
): string | null {
  if (pageProtocol !== 'https:') return null
  try {
    const parsed = new URL(url)
    if (parsed.protocol === 'wss:') return null
    if (LOOPBACK.test(bareHost(parsed.hostname))) return null
  } catch {
    return null
  }
  return 'This ADE is served over HTTPS, so the browser only opens secure (wss://) engine addresses, or ws:// on this machine.'
}

export function engineKind(url: string): EngineKind {
  try {
    const host = bareHost(new URL(url).hostname).toLowerCase()
    if (LOOPBACK.test(host)) return 'local'
    if (host === 'iii.cloud' || host.endsWith('.iii.cloud')) return 'cloud'
    return 'remote'
  } catch {
    return 'remote'
  }
}

export function savedEngineKind(saved: Pick<SavedEngine, 'url' | 'cloud'>) {
  return saved.cloud ? 'cloud' : engineKind(saved.url)
}

export const ENGINE_KIND_LABEL: Record<EngineKind, string> = {
  local: 'Local',
  remote: 'Remote',
  cloud: 'iii Cloud',
}

/** `host:port` (or `host` on a default port), the way the header names engines. */
export function displayAddress(url: string): string {
  try {
    const parsed = new URL(url)
    const host = parsed.port
      ? `${parsed.hostname}:${parsed.port}`
      : parsed.hostname
    const path = parsed.pathname === '/' ? '' : parsed.pathname
    return `${host}${path}`
  } catch {
    return url
  }
}

/** A name from the address, for an engine added without one. */
export function defaultEngineName(url: string): string {
  try {
    const parsed = new URL(url)
    const host = bareHost(parsed.hostname)
    if (LOOPBACK.test(host)) {
      return parsed.port ? `Local engine ${parsed.port}` : 'Local engine'
    }
    return host
  } catch {
    return 'Engine'
  }
}

/**
 * The URL the browser opens: the address, with the token as `?token=`; for
 * an iii Cloud computer, this ADE's relay.
 */
export function engineSocketUrl(
  engine: Pick<SavedEngine, 'url' | 'token' | 'cloud'>,
) {
  if (engine.cloud) {
    return cloudSocketUrl(engine.cloud.team, engine.cloud.computer)
  }
  if (!engine.token) return engine.url
  const url = new URL(engine.url)
  url.searchParams.set('token', engine.token)
  return url.href
}

/** An address safe to show or log: no `token`, no credentials. */
export function redactEngineUrl(url: string): string {
  try {
    const parsed = new URL(url)
    parsed.username = ''
    parsed.password = ''
    if (parsed.searchParams.has('token')) {
      parsed.searchParams.set('token', '…')
    }
    return parsed.href.replace('token=%E2%80%A6', 'token=…')
  } catch {
    return url
  }
}

// ── change notifications (same tab and other tabs) ────────────────────────

const listeners = new Set<() => void>()

function notify(): void {
  for (const listener of [...listeners]) listener()
}

/** Calls `listener` when the saved list changes, here or in another tab. */
export function subscribeEngines(listener: () => void): () => void {
  listeners.add(listener)
  const onStorage = (event: StorageEvent) => {
    if (event.key === null || event.key === LIST_KEY) listener()
  }
  if (typeof window !== 'undefined') {
    window.addEventListener('storage', onStorage)
  }
  return () => {
    listeners.delete(listener)
    if (typeof window !== 'undefined') {
      window.removeEventListener('storage', onStorage)
    }
  }
}
