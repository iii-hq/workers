/**
 * Lazy-initialized singleton iii-browser-sdk client used by ade/web.
 *
 * Bootstrap order:
 *   1. Resolve the engine WebSocket URL from `VITE_ENGINE_WS_URL` or a
 *      relative-path default against `window.location.host`. There is no
 *      HTTP bootstrap — the browser opens a single WebSocket directly to
 *      the engine (dev: through the Vite `/ws` proxy in
 *      `ade/web/vite.config.ts`; prod: through the `ade` worker
 *      which proxies `/ws` to the engine).
 *   2. Open the WebSocket via `iii-browser-sdk::registerWorker(url)`.
 *   3. Mint a stable `browser_id` for this page; per-browser handlers are
 *      registered under `<functionId>::<browserId>`, and the tab's
 *      observers name them as their target, so each call a tab observes is
 *      delivered to this specific browser's connection.
 *
 * Once `_clientPromise` is resolved, every other call (`call`, `on`,
 * `observe`, `dispose`) goes over the single WS connection.
 */

import {
  type Capture,
  type IIIConnectionState,
  type InitOptions,
  type ISdk,
  type RegisterFunctionOptions,
  type RemoteFunctionHandler,
  registerWorker,
  type ObserveSource as SdkObserveSource,
} from 'iii-browser-sdk'
import { cloudConsoleBase } from '@/lib/cloud'
import {
  connectionLostError,
  isConnectionGone,
  notConnectedError,
  onEngineReturned,
  watchConnectionGone,
} from '@/lib/engine-return'
import {
  activeSavedEngine,
  engineSocketUrl,
  redactEngineUrl,
  type SavedEngine,
} from '@/lib/engines'

export type { IIIConnectionState }

/** The function a tab observes, with its args and filters. */
export interface ObserveSource {
  function_id: string
  /**
   * Unset, the namespace resolves as for a call; the engine's own sources
   * (`engine::*`, `configuration::*`, `observability::*`, `stream::*`) are
   * observed in `default`.
   */
  namespace?: string
  /** For a function that takes args; its worker's README lists them. */
  args?: Record<string, unknown>
  /**
   * Select calls by `input`, `output`, `error`, `caller` and `metadata`,
   * each with an explicit operator: `{ 'input.session_id': { $eq: id } }`.
   */
  filters?: Record<string, unknown>
  /**
   * The fields of the observed call the target receives, as the engine's
   * envelope `{ observer_id, status, input?, output?, error?, caller?, ... }`.
   * Unset, the target receives the observed function's output itself (the
   * host captures `output` and hands the handler `envelope.output`).
   */
  capture?: Capture[]
  /**
   * @deprecated iii removed `deliver`; use `capture`. Still accepted from
   * injected UI built against older consoles: `'output'` / `'input'` hand the
   * target that field of the envelope, `'envelope'` the envelope. Never sent
   * to the engine.
   */
  deliver?: 'envelope' | 'input' | 'output'
}

/** Observer options: an explicit id, the metadata sidecar the target receives, and the policy. */
export interface ObserverOptions {
  id?: string
  metadata?: Record<string, unknown>
  max_fires?: number
  expires_in_ms?: number
  max_in_flight?: number
}

export interface CallOptions {
  /** Also while the connection counts as gone (`isConnectionGone`): only for
   *  the question whether the engine is back. */
  evenIfGone?: boolean
  timeoutMs?: number
  namespace?: string
}

/**
 * Where this page's client is connected: the WebSocket it opened (the ADE
 * worker's `/ws` proxy, or a build-time override), the namespace it joined,
 * and — when the ADE worker reports it on `/runtime` — the engine that
 * proxy forwards to, credentials stripped. What the header's engine
 * indicator shows.
 */
export interface EngineConnectionInfo {
  wsUrl: string
  namespace?: string
  engineUrl?: string
  /**
   * Where the Compose daemon registers `compose::*`: its own namespace,
   * which is not this project's when the project joined a daemon another
   * project started. Unset, `compose::*` resolves like any other call.
   */
  composeNamespace?: string
  /**
   * This ADE's compose file: `compose::add` and `compose::remove` without a
   * `file` go to it, not to whichever project the daemon started in.
   */
  composeFile?: string
  /**
   * Set when this page is on an engine saved in the switcher, reached
   * straight from the browser rather than through the ADE worker's proxy.
   * `trusted`: the person lets its worker pages run here, as answered when
   * this page booted. They then come over the engine (`ade::ui::serve`):
   * this origin's `/ui` serves the ADE worker's own engine's.
   */
  saved?: { id: string; name: string; trusted: boolean }
  /**
   * Where a trusted engine's injected UI is read instead, when it can't come
   * over the engine: an iii Cloud computer's console, through this ADE's
   * worker.
   */
  assetBase?: string
}

export interface IiiClient {
  browserId: string
  /** Where this client is connected; fixed for the client's life. */
  connection: EngineConnectionInfo
  /**
   * Call an iii function and await its result. Thin wrapper over the SDK's
   * `call({ function_id, payload })`.
   *
   * The client's default timeout is 5 minutes; pass `timeoutMs` for
   * functions that legitimately run longer (e.g. `context::compact`, whose
   * summariser call is budgeted up to 320s).
   */
  call<T = unknown>(
    functionId: string,
    payload?: Record<string, unknown>,
    options?: CallOptions,
  ): Promise<T>
  /** @deprecated the same function as `call`, for injected UI built against older consoles */
  trigger: IiiClient['call']
  on<P = unknown>(
    functionId: string,
    handler: (payload: P) => void | Promise<void>,
    options?: RegisterFunctionOptions,
  ): () => void
  /**
   * Observe `source` with `target`, a function registered with `on()` by
   * its full id. Returns its disposer, which `dispose()` also runs.
   * Without `capture` the handler receives the event the observed function
   * returned (the host captures `output` and unwraps the envelope); with
   * `capture` it receives the envelope:
   *   const off = client.on('foo', handler)
   *   const offObserver = client.observe(
   *     { function_id: 'session::on-created', filters: { 'input.session_id': { $eq: id } } },
   *     `foo::${client.browserId}`,
   *   )
   * The observer stays pending until its function registers, so observing a
   * source whose worker is absent never fails here.
   */
  observe(
    source: string | ObserveSource,
    target: string,
    options?: ObserverOptions,
  ): () => void
  /** `connected` only once the engine answers again, after a break of a second
   *  or more (`isConnectionGone`). */
  addConnectionStateListener(
    handler: (state: IIIConnectionState) => void,
  ): () => void
  /** The socket's own state: open does not say that the engine is behind it. */
  addSocketStateListener(
    handler: (state: IIIConnectionState) => void,
  ): () => void
  dispose(): Promise<void>
}

interface Deps {
  resolveWsUrl: () => string
  resolveNamespace: () => Promise<string | undefined>
  /** The saved engine this tab is on; `undefined` on the ADE worker's own. */
  savedEngine: () => SavedEngine | undefined
  makeBrowserId: () => string
  registerWorker: (url: string, options?: InitOptions) => ISdk
}

/**
 * Retry the engine at least every 5s (the SDK's default backs off to 30s):
 * after a long outage the ADE should notice the engine's return, and reload
 * onto it, within a few seconds, not half a minute.
 */
const RECONNECTION = { maxDelayMs: 5_000 } as const

let _clientPromise: Promise<IiiClient> | null = null
let _deps: Deps = defaultDeps()
/** The engine URL the ADE worker reported on `/runtime`, if it did. */
let _runtimeEngineUrl: string | undefined
/** The Compose daemon's namespace the ADE worker reported on `/runtime`. */
let _runtimeComposeNamespace: string | undefined
/** The ADE's own compose file the ADE worker reported on `/runtime`. */
let _runtimeComposeFile: string | undefined

function defaultDeps(): Deps {
  return {
    resolveWsUrl,
    resolveNamespace,
    savedEngine: activeSavedEngine,
    makeBrowserId,
    registerWorker: (url, options) => registerWorker(url, options),
  }
}

/**
 * Get (and lazily create) the shared iii-client for this page.
 */
export function getIiiClient(): Promise<IiiClient> {
  if (!_clientPromise) {
    _clientPromise = bootstrap(_deps).catch((error: unknown) => {
      _clientPromise = null
      throw error
    })
  }
  return _clientPromise
}

/**
 * Tear down the shared client. Safe to call multiple times.
 */
export async function disposeIiiClient(): Promise<void> {
  if (!_clientPromise) return
  const client = await _clientPromise.catch(() => null)
  _clientPromise = null
  if (client) await client.dispose()
}

/**
 * Test seam: replace the bootstrap dependencies and wipe the cached client.
 * Tests should call `__resetIiiClientForTests()` in afterEach to restore.
 */
export function __setIiiClientDepsForTests(overrides: Partial<Deps>): void {
  _deps = { ..._deps, ...overrides }
  _clientPromise = null
}

export function __resetIiiClientForTests(): void {
  _deps = defaultDeps()
  _clientPromise = null
  _runtimeEngineUrl = undefined
  _runtimeComposeNamespace = undefined
  _runtimeComposeFile = undefined
}

async function bootstrap(deps: Deps): Promise<IiiClient> {
  const saved = engineWsOverride() ? undefined : deps.savedEngine()
  if (saved) return bootstrapSaved(deps, saved)
  const wsUrl = deps.resolveWsUrl()
  const namespace = await deps.resolveNamespace()
  const browserId = deps.makeBrowserId()
  const sdk = deps.registerWorker(wsUrl, {
    ...(namespace === undefined ? {} : { namespace }),
    reconnectionConfig: RECONNECTION,
  })
  // `/runtime` names the engine behind the ADE's `/ws` proxy. A socket
  // pointed elsewhere (`VITE_ENGINE_WS_URL`) is its own engine, so the
  // proxy's upstream would name the wrong one.
  const engineUrl = engineWsOverride() ? undefined : _runtimeEngineUrl
  const composeNamespace = engineWsOverride()
    ? undefined
    : _runtimeComposeNamespace
  const composeFile = engineWsOverride() ? undefined : _runtimeComposeFile
  return wrapSdk(sdk, browserId, {
    wsUrl,
    ...(namespace === undefined ? {} : { namespace }),
    ...(engineUrl === undefined ? {} : { engineUrl }),
    ...(composeNamespace === undefined ? {} : { composeNamespace }),
    ...(composeFile === undefined ? {} : { composeFile }),
  })
}

/**
 * A saved engine: its own socket, its own namespace (the one pinned or found
 * when it was added, else the engine's `default`), and nothing from this
 * ADE worker's `/runtime`, which describes the worker's engine, not this one.
 */
function bootstrapSaved(deps: Deps, saved: SavedEngine): IiiClient {
  const browserId = deps.makeBrowserId()
  const socketUrl = engineSocketUrl(saved)
  const sdk = deps.registerWorker(socketUrl, {
    ...(saved.namespace ? { namespace: saved.namespace } : {}),
    reconnectionConfig: RECONNECTION,
  })
  return wrapSdk(sdk, browserId, {
    wsUrl: redactEngineUrl(socketUrl),
    ...(saved.namespace ? { namespace: saved.namespace } : {}),
    engineUrl: saved.url,
    saved: {
      id: saved.id,
      name: saved.name,
      trusted: saved.trusted === true,
    },
    ...(saved.cloud
      ? { assetBase: cloudConsoleBase(saved.cloud.team, saved.cloud.computer) }
      : {}),
  })
}

export function wrapSdk(
  sdk: ISdk,
  browserId: string,
  connection: EngineConnectionInfo = { wsUrl: '' },
): IiiClient {
  // Track per-functionId unregister fns so dispose() can clean them all up
  // even if individual `on()` callers forgot.
  const handlerUnregisters = new Set<() => void>()
  // Same idea for observers, so an unmount that forgets to dispose still
  // releases the engine-side observer on dispose().
  const observerDisposers = new Set<() => void>()
  // Observers whose target is handed one field of the envelope (no
  // `capture` asked, or a legacy `deliver`), by observer id.
  const projections = new Map<string, 'input' | 'output'>()

  function project(data: unknown): unknown {
    if (typeof data !== 'object' || data === null) return data
    const observerId = (data as { observer_id?: unknown }).observer_id
    if (typeof observerId !== 'string') return data
    const field = projections.get(observerId)
    if (!field) return data
    // As the raw delivery did: a call without the field gives null.
    return (data as Record<string, unknown>)[field] ?? null
  }

  const DEFAULT_CALL_TIMEOUT_MS = 5 * 60 * 1000
  /** How long a call waits for a connection that has just gone. */
  const HELD_AT_MOST_MS = 10_000

  // Corrected once from the engine's answer when a `compose::*` call misses
  // (an ADE worker too old to report it, or a daemon that moved).
  let composeNamespace = connection.composeNamespace

  function routedNamespace(functionId: string): string | undefined {
    if (isComposeFunction(functionId)) return composeNamespace
    return controlPlaneNamespace(functionId)
  }

  // The engine answers on the connection a call came in on. When that one is
  // gone the answer is too, and the SDK waits for it until the timeout, five
  // minutes by default. Calls made in a blink are sent after it. In a longer
  // break they fail: the SDK would keep them and send them on return, however
  // late that is.
  type Waiting = { sent: boolean; giveUp: (error: Error) => void }
  const waiting = new Set<Waiting>()
  const unanswerable = new Set<Waiting>()
  let connected = false
  let hasConnected = false
  type Held = { send: () => void; fail: (error: Error) => void }
  const held = new Set<Held>()
  const release = (go: (call: Held) => void) => {
    const calls = [...held]
    held.clear()
    for (const call of calls) go(call)
  }
  // Refused for good, the SDK has its own word for it.
  let failed = false
  /** A socket can be open before anybody is behind it: while the connection
   *  counts as gone only the question whether it is back goes out. */
  const settleHeld = () => {
    if (isConnectionGone()) release(({ fail }) => fail(notConnectedError()))
    else if (failed || connected) release(({ send }) => send())
  }
  const offGone = watchConnectionGone(settleHeld)
  sdk.addConnectionStateListener?.((state) => {
    connected = state === 'connected'
    failed = state === 'failed'
    if (connected) hasConnected = true
    settleHeld()
    if (connected) for (const call of waiting) call.sent = true
    else for (const call of waiting) if (call.sent) unanswerable.add(call)
  })
  const giveUpLost = () => {
    const lost = [...unanswerable]
    unanswerable.clear()
    for (const { giveUp } of lost) giveUp(connectionLostError())
  }
  const offReturned = onEngineReturned(giveUpLost)
  // Also before a reload, which waits for what is still being saved.
  const offLost = watchConnectionGone(() => {
    if (!isConnectionGone()) giveUpLost()
  })

  async function sdkCall<T>(
    functionId: string,
    payload: Record<string, unknown>,
    timeoutMs: number,
    namespace: string | undefined,
    evenIfGone = false,
  ): Promise<T> {
    // Again when it breaks once more in the same moment.
    while (!evenIfGone) {
      if (isConnectionGone()) throw notConnectedError()
      if (!hasConnected || failed || connected) break
      let timer: ReturnType<typeof setTimeout> | undefined
      await new Promise<void>((send, fail) => {
        const call: Held = { send, fail }
        held.add(call)
        // A page without the note never hears that it is gone.
        timer = setTimeout(
          () => {
            held.delete(call)
            fail(notConnectedError())
          },
          Math.min(timeoutMs, HELD_AT_MOST_MS),
        )
      }).finally(() => clearTimeout(timer))
    }
    return new Promise<T>((resolve, reject) => {
      const call: Waiting = { sent: connected, giveUp: reject }
      waiting.add(call)
      sdk
        .call<unknown, T>({
          function_id: functionId,
          payload,
          timeoutMs,
          ...(namespace === undefined ? {} : { namespace }),
        })
        .then(resolve, reject)
        .finally(() => {
          waiting.delete(call)
          unanswerable.delete(call)
        })
    })
  }

  async function call<T>(
    functionId: string,
    payload: Record<string, unknown> = {},
    options?: CallOptions,
  ): Promise<T> {
    const timeoutMs = options?.timeoutMs ?? DEFAULT_CALL_TIMEOUT_MS
    if (
      connection.composeFile &&
      PROJECT_SCOPED_COMPOSE.has(functionId) &&
      payload.file === undefined
    ) {
      payload = { file: connection.composeFile, ...payload }
    }
    if (options?.namespace !== undefined) {
      return sdkCall<T>(
        functionId,
        payload,
        timeoutMs,
        options.namespace,
        options.evenIfGone,
      )
    }
    const namespace = routedNamespace(functionId)
    try {
      return await sdkCall<T>(
        functionId,
        payload,
        timeoutMs,
        namespace,
        options?.evenIfGone,
      )
    } catch (error) {
      // Compose serves `compose::*` only in its daemon's namespace. When the
      // engine names it, follow it: otherwise every install fails with
      // "Function compose::add not found in namespace default".
      const hinted = isComposeFunction(functionId)
        ? registeredNamespace(error)
        : undefined
      if (hinted === undefined || hinted === namespace) throw error
      composeNamespace = hinted
      return sdkCall<T>(functionId, payload, timeoutMs, hinted)
    }
  }

  // One SDK registration per function id, fanned out to every attached
  // listener. The SDK throws on a duplicate id, but two live streams
  // legitimately bind the same constant handler id (e.g. a still-streaming
  // session's turn-completed handler alongside a new session's) — letting
  // that throw killed the new session's send silently. The SDK registration
  // is released when the last listener detaches.
  const fanouts = new Map<
    string,
    {
      listeners: Set<(data: unknown) => void | Promise<void>>
      release: () => void
    }
  >()

  function on<P>(
    functionId: string,
    handler: (payload: P) => void | Promise<void>,
    options?: RegisterFunctionOptions,
  ): () => void {
    const id = `${functionId}::${browserId}`
    let entry = fanouts.get(id)
    if (!entry) {
      const listeners = new Set<(data: unknown) => void | Promise<void>>()
      // Wrap to satisfy the SDK's RemoteFunctionHandler signature (returns
      // Promise<unknown>). We never want to send a result back, and one
      // listener's failure must not starve the others.
      const wrapped: RemoteFunctionHandler = async (data: unknown) => {
        const delivered = project(data)
        await Promise.allSettled(
          [...listeners].map(async (fn) => fn(delivered)),
        )
        return null
      }
      // Every handler registered here is a browser-local console plumbing fn
      // (traces, sessions, worktree events, ...) — none are meant for other
      // workers (e.g. harness) to discover, so default them out of
      // `engine::functions::list`. Callers can still override via `options`.
      // Nobody observes one: what arrives here, such as a terminal's output,
      // goes to the page alone. The ADE's proxy stamps that on this worker's
      // engine. A page on a saved engine may connect without the proxy, so it
      // says so itself; the SDK then holds the registration until the engine
      // has greeted the connection. A build pointed at an engine of its own
      // (`VITE_ENGINE_WS_URL`), as `pnpm dev` is, leaves them observable.
      const ref = sdk.registerFunction(id, wrapped, {
        metadata: { internal: true },
        ...options,
        ...(connection.saved ? { observable: false } : {}),
      })
      entry = {
        listeners,
        release: () => {
          try {
            ref.unregister()
          } catch {
            // SDK already disposed; nothing to do.
          }
        },
      }
      fanouts.set(id, entry)
    }
    const fanout = entry
    const listener = (data: unknown) => handler(data as P)
    fanout.listeners.add(listener)
    let active = true
    const unregister = () => {
      if (!active) return
      active = false
      handlerUnregisters.delete(unregister)
      fanout.listeners.delete(listener)
      if (fanout.listeners.size === 0) {
        fanouts.delete(id)
        fanout.release()
      }
    }
    handlerUnregisters.add(unregister)
    return unregister
  }

  function observe(
    source: string | ObserveSource,
    target: string,
    options?: ObserverOptions,
  ): () => void {
    const spec: ObserveSource =
      typeof source === 'string' ? { function_id: source } : source
    const namespace =
      spec.namespace ??
      (isComposeFunction(spec.function_id)
        ? composeNamespace
        : sourceNamespace(spec.function_id))
    const { deliver, capture, ...rest } = spec
    const field = capture
      ? undefined
      : deliver === 'envelope'
        ? undefined
        : (deliver ?? 'output')
    const sent = capture ?? (field ? [field] : undefined)
    const handle = sdk.observe(
      {
        ...rest,
        ...(sent ? { capture: sent } : {}),
        ...(namespace === undefined ? {} : { namespace }),
      } as SdkObserveSource,
      target,
      options,
    )
    if (field) projections.set(handle.id, field)
    let active = true
    const disposeObserver = () => {
      if (!active) return
      active = false
      observerDisposers.delete(disposeObserver)
      projections.delete(handle.id)
      handle.dispose().catch(() => {
        // SDK already disposed; the engine drops the observer with the tab.
      })
    }
    observerDisposers.add(disposeObserver)
    return disposeObserver
  }

  function addSocketStateListener(
    handler: (state: IIIConnectionState) => void,
  ): () => void {
    return sdk.addConnectionStateListener(handler)
  }

  function addConnectionStateListener(
    handler: (state: IIIConnectionState) => void,
  ): () => void {
    let socket: IIIConnectionState = 'connecting'
    let told: IIIConnectionState | undefined
    const tell = () => {
      const state =
        socket === 'connected' && isConnectionGone() ? 'reconnecting' : socket
      if (state === told) return
      told = state
      handler(state)
    }
    const offSocket = sdk.addConnectionStateListener((state) => {
      socket = state
      tell()
    })
    const offWatch = watchConnectionGone(tell)
    return () => {
      offSocket()
      offWatch()
    }
  }

  async function dispose(): Promise<void> {
    offReturned()
    offLost()
    offGone()
    release(({ fail }) => fail(notConnectedError()))
    for (const unregister of [...handlerUnregisters]) {
      unregister()
    }
    for (const disposeObserver of [...observerDisposers]) {
      disposeObserver()
    }
    await sdk.shutdown()
  }

  return {
    browserId,
    connection,
    call,
    trigger: call,
    on,
    observe,
    addConnectionStateListener,
    addSocketStateListener,
    dispose,
  }
}

/**
 * Resolve the engine WebSocket URL. Browser preference order:
 *   1. `VITE_ENGINE_WS_URL` if set at build time.
 *   2. Relative path against `window.location` (`wss://` for HTTPS pages,
 *      `ws://` otherwise) so dev hits the Vite `/ws` proxy and prod hits
 *      the `ade` worker (or whatever reverse proxy) forwarding `/ws`
 *      to the engine.
 * Outside a browser (tests), default to `ws://127.0.0.1:49134`.
 */
function engineWsOverride(): string | undefined {
  const override = import.meta.env?.VITE_ENGINE_WS_URL as string | undefined
  return typeof override === 'string' && override.length > 0
    ? override
    : undefined
}

function resolveWsUrl(): string {
  const override = engineWsOverride()
  if (override) return override
  if (typeof window !== 'undefined' && window.location) {
    const url = new URL('./ws', window.location.href)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    return url.href
  }
  return 'ws://127.0.0.1:49134'
}

/**
 * Read the namespace from the ADE worker that serves this SPA. Browser
 * clients have no `III_NAMESPACE` environment variable, so the namespace must
 * be passed explicitly to iii-browser-sdk 0.23.
 */
async function resolveNamespace(): Promise<string | undefined> {
  if (typeof window === 'undefined' || !window.location) return undefined
  const url = new URL('./runtime', window.location.href)
  let response: Response
  try {
    response = await fetch(url, {
      cache: 'no-store',
      signal: AbortSignal.timeout(10_000),
    })
  } catch (cause) {
    throw new Error(
      'Runtime namespace request failed; refusing to connect to default',
      { cause },
    )
  }
  if (!response.ok) {
    throw new Error(
      `Runtime namespace request failed with HTTP ${response.status}; refusing to connect to default`,
    )
  }
  const value = (await response.json()) as {
    namespace?: unknown
    engine_url?: unknown
    compose_namespace?: unknown
    compose_file?: unknown
  }
  // Older ADE workers do not report the engine; the indicator then names
  // the proxy it reached instead.
  _runtimeEngineUrl =
    typeof value.engine_url === 'string' && value.engine_url.length > 0
      ? value.engine_url
      : undefined
  // Older ADE workers do not report it; `compose::*` then follows the
  // engine's "registered in namespace(s)" answer.
  _runtimeComposeNamespace =
    typeof value.compose_namespace === 'string' &&
    value.compose_namespace.length > 0
      ? value.compose_namespace
      : undefined
  _runtimeComposeFile =
    typeof value.compose_file === 'string' && value.compose_file.length > 0
      ? value.compose_file
      : undefined
  if (value.namespace === null || value.namespace === undefined)
    return undefined
  if (typeof value.namespace === 'string' && value.namespace.length > 0) {
    return value.namespace
  }
  throw new Error(
    'Runtime namespace response is invalid; refusing to connect to default',
  )
}

/** Engine-owned functions (control plane, iii-sandbox) are registered only in `default`. */
function controlPlaneNamespace(functionId: string): string | undefined {
  return /^(configuration|engine|worker|sandbox)::/.test(functionId)
    ? 'default'
    : undefined
}

/** Compose writes that land in one project: `file` picks which. */
const PROJECT_SCOPED_COMPOSE = new Set(['compose::add', 'compose::remove'])

/** Registered by the Compose daemon, in the daemon's namespace. */
function isComposeFunction(functionId: string): boolean {
  return functionId.startsWith('compose::')
}

/**
 * The namespace a `function_not_found` answer says the function lives in:
 * "Function compose::add not found in namespace default. It is registered
 * in namespace(s): my-project." The first one when it names several.
 */
export function registeredNamespace(error: unknown): string | undefined {
  if (typeof error !== 'object' || error === null) return undefined
  const { code, message } = error as { code?: unknown; message?: unknown }
  if (code !== undefined && code !== 'function_not_found') return undefined
  if (typeof message !== 'string') return undefined
  // A namespace may hold dots; the sentence's closing one is not part of it.
  return message.match(
    /registered in namespace\(s\):\s*([\w-]+(?:\.[\w-]+)*)/i,
  )?.[1]
}

/** The engine's own sources are hosted only in `default`. */
function sourceNamespace(functionId: string): string | undefined {
  return /^(configuration|engine|observability|stream)::/.test(functionId)
    ? 'default'
    : undefined
}

function makeBrowserId(): string {
  // crypto.randomUUID() only exists in secure contexts (https / localhost);
  // http://<LAN-IP> origins have `crypto` without it, hence the guard.
  if (
    typeof crypto !== 'undefined' &&
    typeof crypto.randomUUID === 'function'
  ) {
    return `console-${crypto.randomUUID()}`
  }
  const rand = Math.random().toString(36).slice(2, 10)
  return `console-${Date.now().toString(36)}-${rand}`
}
