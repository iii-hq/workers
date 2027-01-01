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
import {
  detectedMachine,
  isMachineKind,
  type MachineKind,
} from './machine-kind'

/** The engine behind this ADE worker's `/ws`. */
export const HOME_ENGINE_ID = 'home'

/** The engine's own default port (the iii app's `Env.defaultPort`). */
export const DEFAULT_ENGINE_PORT = 49134

const LIST_KEY = 'iii-engines'
/** What this browser calls the home engine, which is never in the list. */
const HOME_KEY = 'iii-engine-home'
/**
 * The address of each engine the person said yes to opening, by id. Empty:
 * none yet. Missing: saved before this was asked. Under a key of its own,
 * which an older ADE in another tab leaves alone when it writes the list.
 */
const YES_KEY = 'iii-engine-yes'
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
  /** The machine the person picked an icon of; unset: the detected one. */
  icon?: MachineKind
  /** Listed right after the home engine. */
  pinned?: boolean
  /** Switched off: kept in the list, never checked and never offered. */
  off?: boolean
  /** What it called itself when it was last read; a typed `name` goes before it. */
  given?: string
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
  icon: MachineKind
  /** The home engine under a name the person gave it. */
  renamed?: boolean
  /** Its name is the engine's own, the same on every device. */
  given?: true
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
  HOME_KEY,
  YES_KEY,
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
      ...(isMachineKind(engine.icon) ? { icon: engine.icon } : {}),
      ...(engine.pinned === true ? { pinned: true } : {}),
      ...(engine.off === true ? { off: true } : {}),
      ...(typeof engine.given === 'string' && engine.given
        ? { given: engine.given }
        : {}),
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

/** What to say when it did. */
export const NOT_SAVED =
  'Not saved: this browser refused it (private mode or full storage).'

/** `false` when this browser refused to keep it. */
export function upsertSavedEngine(engine: SavedEngine): boolean {
  const list = loadSavedEngines()
  const at = list.findIndex((e) => e.id === engine.id)
  const before = list[at]
  // A new engine, or another address for one from before the question, waits
  // for a yes from here on.
  const waits =
    (!before || shownAddress(before) !== shownAddress(engine)) &&
    loadYes()[engine.id] === undefined
  if (waits && !saveYes(engine.id, '')) return false
  if (at === -1) list.push(engine)
  else list[at] = engine
  if (saveList(list)) return true
  if (waits) saveYes(engine.id, null)
  return false
}

/** Put a removed engine back where it was, with the answer it had. */
export function restoreSavedEngine(engine: SavedEngine, at: number): boolean {
  const list = loadSavedEngines()
  if (list.some((e) => e.id === engine.id)) return true
  return saveList([...list.slice(0, at), engine, ...list.slice(at)])
}

function loadYes(): Record<string, string> {
  try {
    const kept: unknown = JSON.parse(read(store(), YES_KEY) ?? '{}')
    if (typeof kept !== 'object' || kept === null) return {}
    return Object.fromEntries(
      Object.entries(kept).filter(([, address]) => typeof address === 'string'),
    )
  } catch {
    return {}
  }
}

function saveYes(id: string, address: string | null): boolean {
  const { [id]: _was, ...rest } = loadYes()
  return write(
    store(),
    YES_KEY,
    JSON.stringify(address === null ? rest : { ...rest, [id]: address }),
  )
}

/** The whole address, as the question shows it: no token in it. */
export function shownAddress(engine: Pick<SavedEngine, 'url'>): string {
  return splitToken(engine.url).url
}

/** Whether to open it without asking: it runs on this machine, or the person
 *  said yes to exactly this address. */
export function mayOpen(engine: SavedEngine): boolean {
  return (
    savedEngineKind(engine) === 'local' ||
    loadYes()[engine.id] === shownAddress(engine)
  )
}

/** Whether a tab that is on it may stay: as `mayOpen`, or it was opened
 *  before anything was asked. */
export function mayStay(engine: SavedEngine): boolean {
  return loadYes()[engine.id] === undefined || mayOpen(engine)
}

/** Keep the person's yes to its address. `false` when the browser refused. */
export function sayYes(engine: SavedEngine): boolean {
  return saveYes(engine.id, shownAddress(engine))
}

/** A no: new tabs don't open on it, and don't ask again. That goes for one
 *  saved before the question too; tabs that are on it stay. */
export function sayNo(id: string): void {
  const engine = loadSavedEngines().find((e) => e.id === id)
  if (engine && !mayOpen(engine) && read(store(), ACTIVE_KEY) === id) {
    write(store(), ACTIVE_KEY, null)
  }
}

/** Forget the answer with everything else of a removed engine. */
export function forgetYes(id: string): void {
  saveYes(id, null)
}

/** An address without its `?token=`, which belongs in the token's field. */
export function splitToken(url: string): { url: string; token?: string } {
  const parsed = new URL(url)
  const token = parsed.searchParams.get('token')
  if (token === null) return { url }
  parsed.searchParams.delete('token')
  const bare = parsed.pathname === '/' && !parsed.search
  return {
    url: bare ? parsed.href.replace(/\/$/, '') : parsed.href,
    ...(token ? { token } : {}),
  }
}

/** The home engine's name and icon in this browser. */
export function loadHomeLook(): {
  name?: string
  icon?: MachineKind
  given?: string
} {
  try {
    const v = JSON.parse(read(store(), HOME_KEY) ?? '{}') as {
      name?: unknown
      icon?: unknown
      given?: unknown
    } | null
    return {
      ...(typeof v?.name === 'string' && v.name ? { name: v.name } : {}),
      ...(isMachineKind(v?.icon) ? { icon: v.icon } : {}),
      ...(typeof v?.given === 'string' && v.given ? { given: v.given } : {}),
    }
  } catch {
    return {}
  }
}

export interface EngineChange {
  /** Empty: the name it has without one. */
  name?: string
  /** `null`: the detected one again. */
  icon?: MachineKind | null
  /** Not for the home engine: it is always first and always on. */
  pinned?: boolean
  off?: boolean
}

/**
 * Change how this browser lists an engine. `false` when the browser refused
 * to keep it; an engine removed in another tab has nothing left to change.
 */
export function changeEngine(id: string, change: EngineChange): boolean {
  const name = change.name?.trim()
  if (id === HOME_ENGINE_ID) {
    const look = {
      ...loadHomeLook(),
      ...(name === undefined ? {} : { name: name || undefined }),
      ...(change.icon === undefined ? {} : { icon: change.icon ?? undefined }),
    }
    const saved = write(store(), HOME_KEY, JSON.stringify(look))
    notify()
    return saved
  }
  const engine = loadSavedEngines().find((e) => e.id === id)
  if (!engine) return true
  const saved = upsertSavedEngine({
    ...engine,
    ...(name === undefined
      ? {}
      : { name: name || defaultEngineName(engine.url) }),
    ...(change.icon === undefined ? {} : { icon: change.icon ?? undefined }),
    ...(change.pinned === undefined ? {} : { pinned: change.pinned }),
    ...(change.off === undefined ? {} : { off: change.off }),
  })
  // A new tab doesn't open on an engine that is switched off.
  if (saved && change.off && read(store(), ACTIVE_KEY) === id) {
    write(store(), ACTIVE_KEY, null)
  }
  return saved
}

/** Remember what an engine calls itself; `null` when it has no name. */
export function noteGivenName(id: string, given: string | null): void {
  if (id === HOME_ENGINE_ID) {
    const look = loadHomeLook()
    if ((look.given ?? null) === given) return
    write(
      store(),
      HOME_KEY,
      JSON.stringify({ ...look, given: given ?? undefined }),
    )
    notify()
    return
  }
  const engine = loadSavedEngines().find((e) => e.id === id)
  if (!engine || (engine.given ?? null) === given) return
  upsertSavedEngine({ ...engine, given: given ?? undefined })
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
 * home engine instead; this tab's choice is the caller's to change. `false`
 * when the browser refused to keep it, so the engine is still there.
 */
export function removeSavedEngine(id: string): boolean {
  if (!saveList(loadSavedEngines().filter((e) => e.id !== id))) return false
  if (read(store(), ACTIVE_KEY) === id) write(store(), ACTIVE_KEY, null)
  return true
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
  const own = read(tabStore(), TAB_ACTIVE_KEY)
  const id = own ?? read(store(), ACTIVE_KEY)
  if (!id || id === HOME_ENGINE_ID) return HOME_ENGINE_ID
  // A removed engine falls back to home rather than to a dead address, and so
  // does one that got an address nobody has said yes to. One that is switched
  // off keeps the tab that is on it and gets no new one.
  const engine = loadSavedEngines().find((e) => e.id === id)
  return engine && (own !== null || !engine.off) && mayStay(engine)
    ? id
    : HOME_ENGINE_ID
}

/** The engine this tab was on, or a new one would open on, when its new
 *  address waits for a yes. */
export function waitingEngineId(): string | null {
  const id = read(tabStore(), TAB_ACTIVE_KEY) ?? read(store(), ACTIVE_KEY)
  const engine = loadSavedEngines().find((e) => e.id === id)
  return engine && !mayStay(engine) ? engine.id : null
}

/** Scheme, host and port of an address; `null` for one that can't be read. */
export function serverOf(address: string): string | null {
  const parsed = parseEngineAddress(address)
  if (!parsed.ok) return null
  const url = new URL(parsed.url)
  return `${url.protocol}//${url.host}`
}

/** The whole of an address but its token; `null` for one that can't be read. */
export function addressOf(address: string): string | null {
  const parsed = parseEngineAddress(address)
  return parsed.ok ? splitToken(parsed.url).url : null
}

/** The saved engine this tab is on; `undefined` on the home engine. */
export function activeSavedEngine(): SavedEngine | undefined {
  const id = activeEngineId()
  if (id === HOME_ENGINE_ID) return undefined
  return loadSavedEngines().find((e) => e.id === id)
}

let connected: SavedEngine | undefined

/** What this page connected with: the list may have changed since. */
export function noteConnectedEngine(engine: SavedEngine): void {
  connected = engine
}

export function connectedEngine(): SavedEngine | undefined {
  return connected
}

/**
 * Make `id` this tab's engine, and the one new tabs open on. Takes effect on
 * reload. `false` when this tab's choice couldn't be saved: a reload would
 * land on the old engine, so the caller must not report a switch.
 */
export function setActiveEngine(id: string): boolean {
  if (!write(tabStore(), TAB_ACTIVE_KEY, id)) return false
  // New tabs following along is a nicety; this tab's choice is the switch.
  write(store(), ACTIVE_KEY, id)
  return true
}

/**
 * Remember what a switch is about to change. The function returned puts it
 * back: this tab's engine, and the one new tabs open on, unless another tab
 * has chosen since.
 */
export function rememberChoice(tabEngine: string): (chosen: string) => void {
  const forNewTabs = read(store(), ACTIVE_KEY)
  return (chosen) => {
    write(tabStore(), TAB_ACTIVE_KEY, tabEngine)
    // Empty when another tab switched the chosen one off or removed it.
    const now = read(store(), ACTIVE_KEY)
    if (now === null || now === chosen) {
      write(store(), ACTIVE_KEY, forNewTabs)
    }
  }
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
 * Every engine this browser knows: home first, then the pinned ones, then the
 * rest, each group in the order it was added. `homeAddress` names the home
 * engine when the ADE worker reported it.
 */
export function engineChoices(homeAddress?: string): EngineChoice[] {
  const look = loadHomeLook()
  const homeKind = homeAddress ? engineKind(homeAddress) : 'local'
  const home: EngineChoice = {
    id: HOME_ENGINE_ID,
    name: look.name ?? look.given ?? 'This ADE’s engine',
    address: homeAddress ? displayAddress(homeAddress) : 'Through this ADE',
    kind: homeKind,
    home: true,
    icon: look.icon ?? detectedMachine(homeKind),
    ...(look.name || look.given ? { renamed: true } : {}),
    ...(!look.name && look.given ? { given: true as const } : {}),
  }
  const saved = loadSavedEngines()
  return [
    home,
    ...[
      ...saved.filter((e) => e.pinned),
      ...saved.filter((e) => !e.pinned),
    ].map(engineChoice),
  ]
}

/** Nobody typed a name here, and an iii Cloud computer has one from there. */
function takesGivenName(
  saved: SavedEngine,
): saved is SavedEngine & { given: string } {
  return (
    saved.given !== undefined &&
    !saved.cloud &&
    saved.name === defaultEngineName(saved.url)
  )
}

/** A saved engine as the lists show it. */
export function engineChoice(saved: SavedEngine): EngineChoice {
  const kind = savedEngineKind(saved)
  return {
    id: saved.id,
    name: takesGivenName(saved) ? saved.given : saved.name,
    address: displayAddress(saved.url),
    kind,
    home: false,
    saved,
    icon: saved.icon ?? detectedMachine(kind),
    ...(takesGivenName(saved) ? { given: true as const } : {}),
  }
}

/** Everything `engineChoices` reads, as one string that changes with it. */
export function engineChoicesKey(): string {
  return JSON.stringify([loadHomeLook(), loadSavedEngines()])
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
    if (
      !parsed.username &&
      !parsed.password &&
      !parsed.searchParams.has('token')
    ) {
      return url
    }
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
    if (
      event.key === null ||
      event.key === LIST_KEY ||
      event.key === HOME_KEY
    ) {
      listener()
    }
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
