/**
 * Checking an engine, and moving this tab onto one.
 *
 * A check opens a short-lived connection of its own (never the page's) and
 * asks the engine one question only it answers, `engine::workers::list`.
 * An open socket alone proves nothing: the ADE worker's `/ws` proxy accepts
 * a socket before it dials its engine, and an auth function may accept a
 * socket and then close it.
 *
 * A switch checks the target, saves it as this tab's engine and reloads the
 * page, so every socket, observer, query and module of the engine before is
 * gone; storage is scoped per engine at boot (`engine-storage`).
 */

import { type ISdk, registerWorker } from 'iii-browser-sdk'
import { useSyncExternalStore } from 'react'
import type { CallFn } from './attachments/shared'
import { PUT_ATTACHMENT_FUNCTION_ID } from './attachments/store'
import {
  type CloudComputer,
  CloudError,
  cloud,
  computerGone,
  computerSettling,
} from './cloud'
import { markComputerGone } from './cloud-gone'
import { editedElsewhere } from './edit-engine'
import { readEngineName } from './engine-name'
import { bootEngineId, forgetEngineStorageLater } from './engine-storage'
import {
  type EngineChoice,
  engineChoice,
  engineSocketUrl,
  HOME_ENGINE_ID,
  loadSavedEngines,
  markArriving,
  mayOpen,
  mixedContentError,
  NOT_SAVED,
  rememberChoice,
  removeSavedEngine,
  restoreSavedEngine,
  type SavedEngine,
  sayNo,
  sayYes,
  setActiveEngine,
  takeArriving,
  upsertSavedEngine,
} from './engines'

export const ENGINE_CHECK_TIMEOUT_MS = 8_000
/** How long "Connected" shows before the page reloads onto the engine. */
export const ENGINE_SWITCH_SETTLE_MS = 450
/**
 * How long after asking for the reload the page may still be here before
 * "Stay here" shows: the reload was refused (unsaved edits), or is slow.
 */
export const ENGINE_RELOAD_STUCK_MS = 4_000

/** Workers whose namespace is the project's: where an ADE joins. */
const PROJECT_WORKERS = ['harness', 'ade', 'session-manager', 'llm-router']

export type EngineCheck =
  | {
      ok: true
      namespace?: string
      workers: number
      /** What it calls itself, `null` for nothing; absent when it didn't say. */
      name?: string | null
    }
  | {
      ok: false
      reason: 'insecure' | 'unreachable' | 'closed' | 'refused'
      message: string
    }

export interface EngineTarget {
  url: string
  token?: string
  namespace?: string
}

interface CheckDeps {
  register: (url: string, options: Parameters<typeof registerWorker>[1]) => ISdk
  /** The home engine's socket: this ADE worker's `/ws`. */
  homeSocketUrl: () => string
  /** Where the home engine's chats are, as this ADE's worker says. */
  homeNamespace: () => Promise<string | undefined>
}

const defaultDeps: CheckDeps = {
  register: (url, options) => registerWorker(url, options),
  homeSocketUrl: () => {
    const url = new URL('./ws', window.location.href)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    return url.href
  },
  homeNamespace: async () => {
    const response = await fetch(new URL('./runtime', window.location.href), {
      cache: 'no-store',
      signal: AbortSignal.timeout(ENGINE_CHECK_TIMEOUT_MS),
    })
    if (!response.ok) throw new Error(`HTTP ${response.status}`)
    const { namespace } = (await response.json()) as { namespace?: unknown }
    return typeof namespace === 'string' && namespace ? namespace : undefined
  },
}
let deps = defaultDeps

/** Test seam. */
export function __setEngineCheckDepsForTests(next: Partial<CheckDeps> | null) {
  deps = next ? { ...defaultDeps, ...next } : defaultDeps
}

/**
 * The namespace an ADE should join on this engine: where its project's
 * workers run (the harness first), unless that is `default` or nothing
 * runs. The browser cannot read the engine's console `/runtime` across
 * origins, as the iii app does, so it reads the engine's own worker list.
 */
export function projectNamespace(listed: unknown): string | undefined {
  const workers = (listed as { workers?: unknown })?.workers
  if (!Array.isArray(workers)) return undefined
  for (const name of PROJECT_WORKERS) {
    const found = workers.find(
      (w) =>
        typeof w === 'object' &&
        w !== null &&
        (w as { name?: unknown }).name === name &&
        typeof (w as { namespace?: unknown }).namespace === 'string',
    ) as { namespace: string } | undefined
    if (found?.namespace && found.namespace !== 'default') {
      return found.namespace
    }
  }
  return undefined
}

function where(url: string): string {
  try {
    const parsed = new URL(url)
    return parsed.port ? `${parsed.hostname}:${parsed.port}` : parsed.hostname
  } catch {
    return url
  }
}

/** An engine that has no name to give is not waited for. */
const NAME_WITHIN_MS = 2_000

/** Check that `target` answers, and find its namespace when none is pinned. */
export async function checkEngine(
  target: EngineTarget | typeof HOME_ENGINE_ID,
  timeoutMs = ENGINE_CHECK_TIMEOUT_MS,
  { withName = false }: { withName?: boolean } = {},
): Promise<EngineCheck> {
  const home = target === HOME_ENGINE_ID
  const url = home ? deps.homeSocketUrl() : engineSocketUrl(target)
  const label = home ? 'this ADE’s engine' : `the engine at ${where(url)}`
  if (!home) {
    const insecure = mixedContentError(url)
    if (insecure) return { ok: false, reason: 'insecure', message: insecure }
  }
  let sdk: ISdk
  try {
    sdk = deps.register(url, {
      workerName: `ade-engine-check-${Math.random().toString(36).slice(2, 10)}`,
      ...(!home && target.namespace ? { namespace: target.namespace } : {}),
      // One attempt: a check that retries would hang on a dead address.
      reconnectionConfig: { maxRetries: 0 },
      invocationTimeoutMs: timeoutMs,
    })
  } catch {
    return {
      ok: false,
      reason: 'unreachable',
      message: `This isn’t an address the browser can open.`,
    }
  }
  let opened = false
  let closedAfterOpen = false
  let off: (() => void) | undefined
  // The SDK leaves a call waiting when its socket closes.
  let closed = () => {}
  const closing = new Promise<never>((_, reject) => {
    closed = () => reject(new Error('closed'))
  })
  closing.catch(() => undefined)
  const socket = new Promise<boolean>((resolve) => {
    off = sdk.addConnectionStateListener((state) => {
      if (state === 'connected') {
        opened = true
        resolve(true)
      } else if (state === 'failed' || state === 'disconnected') {
        if (opened) {
          closedAfterOpen = true
          closed()
        } else if (state === 'failed') resolve(false)
      }
    })
  })
  // One limit for the whole check, the connection and the answer.
  let late = false
  let clock: ReturnType<typeof setTimeout> | undefined
  const timer = new Promise<false>((resolve) => {
    clock = setTimeout(() => {
      late = true
      resolve(false)
    }, timeoutMs)
  })
  try {
    if (!(await Promise.race([socket, timer]))) {
      return {
        ok: false,
        reason: 'unreachable',
        message: `Unable to reach ${label}. Check the address and that the engine is running.`,
      }
    }
    let listed: unknown
    try {
      listed = await Promise.race([
        sdk.call({
          function_id: 'engine::workers::list',
          payload: {},
          timeoutMs,
          namespace: 'default',
        }),
        closing,
        timer.then(() => Promise.reject(new Error('late'))),
      ])
    } catch (error) {
      if (closedAfterOpen) {
        return {
          ok: false,
          reason: 'closed',
          message: home
            ? 'This ADE’s worker is running, but its engine isn’t answering.'
            : `${label.charAt(0).toUpperCase()}${label.slice(1)} closed the connection. If it needs an access token, check the token.`,
        }
      }
      if (late) {
        return {
          ok: false,
          reason: 'unreachable',
          message: home
            ? 'This ADE’s engine isn’t answering.'
            : `${label.charAt(0).toUpperCase()}${label.slice(1)} took the connection but didn’t answer.`,
        }
      }
      const detail =
        error instanceof Error && error.message ? ` (${error.message})` : ''
      return {
        ok: false,
        reason: 'refused',
        message: home
          ? `This ADE’s engine isn’t answering${detail}.`
          : `${label.charAt(0).toUpperCase()}${label.slice(1)} didn’t answer this ADE${detail}. If it needs an access token, check the token.`,
      }
    }
    const workers = (listed as { workers?: unknown })?.workers
    const namespace =
      !home && target.namespace ? target.namespace : projectNamespace(listed)
    const name = withName
      ? await Promise.race([
          readEngineName((function_id, payload) =>
            sdk.call({
              function_id,
              payload,
              timeoutMs: NAME_WITHIN_MS,
              namespace: 'default',
            }),
          ),
          closing,
          timer.then(() => undefined),
        ]).catch(() => undefined)
      : undefined
    return {
      ok: true,
      ...(name === undefined ? {} : { name }),
      ...(namespace ? { namespace } : {}),
      workers: Array.isArray(workers) ? workers.length : 0,
    }
  } finally {
    clearTimeout(clock)
    off?.()
    void sdk.shutdown().catch(() => undefined)
  }
}

/** How long one step of taking a draft along may take. */
const CARRY_STEP_TIMEOUT_MS = 15_000
/** And one file, as long as when it is attached. */
const CARRY_FILE_TIMEOUT_MS = 5 * 60_000

/**
 * Talk to an engine on a connection of its own, never the page's. A call
 * that is waiting rejects when the connection closes, or at `signal`.
 */
async function onEngine(
  target: EngineTarget | typeof HOME_ENGINE_ID,
  namespace: string | undefined,
  work: (call: CallFn) => Promise<void>,
  signal?: AbortSignal,
): Promise<void> {
  const url =
    target === HOME_ENGINE_ID ? deps.homeSocketUrl() : engineSocketUrl(target)
  const sdk = deps.register(url, {
    workerName: `ade-carry-${Math.random().toString(36).slice(2, 10)}`,
    ...(namespace ? { namespace } : {}),
    reconnectionConfig: { maxRetries: 0 },
    invocationTimeoutMs: CARRY_FILE_TIMEOUT_MS,
  })
  let closed = () => {}
  const closing = new Promise<never>((_, reject) => {
    closed = () => reject(new Error('The connection closed'))
  })
  closing.catch(() => undefined)
  signal?.addEventListener('abort', closed, { once: true })
  const off = sdk.addConnectionStateListener((state) => {
    if (state === 'failed' || state === 'disconnected') closed()
  })
  try {
    await work(async (function_id, payload) => {
      // Asked to stop before or between two steps: nothing more is sent.
      if (signal?.aborted) throw new Error('Stopped')
      return Promise.race([
        sdk.call({
          function_id,
          payload,
          timeoutMs:
            function_id === PUT_ATTACHMENT_FUNCTION_ID
              ? CARRY_FILE_TIMEOUT_MS
              : CARRY_STEP_TIMEOUT_MS,
          ...(namespace ? { namespace } : {}),
        }),
        closing,
      ])
    })
  } finally {
    off?.()
    void sdk.shutdown().catch(() => undefined)
  }
}

/** What a switch takes along to the engine it goes to. */
export interface Carry {
  /** Write it over there, as it is now. Rejects with a sentence for the
   *  person, and may leave something behind for `undo`. */
  write: (call: CallFn) => Promise<void>
  /** The switch came to nothing: take it back out over there. */
  undo: (call: CallFn) => Promise<void>
  /** Whether something was added here since it was written. */
  changed: () => boolean
  /** Where the page opens over there. */
  hash: string
  /** This page is going: it may let go of what was taken along. */
  left: () => void
}

export interface SwitchOptions {
  start?: boolean
  removing?: string
  carry?: Carry
}

/** What is still being taken back out. It ends before the same is written
 *  again, or it would remove what "Try again" has just taken along. */
const undoing = new WeakMap<Carry, Promise<void>>()

/** Stop writing what goes along: the person stays. */
let stopCarrying: (() => void) | null = null

// ── the switch, as the overlay shows it ───────────────────────────────────

export type SwitchState =
  | { phase: 'idle' }
  /** Not opened before: the person says yes or no first. */
  | {
      phase: 'asking'
      target: EngineChoice
      options: SwitchOptions
    }
  /** With `carry` the person may still stay: a file can take a while. */
  | { phase: 'checking'; target: EngineChoice; carry?: Carry }
  /** An iii Cloud computer on its way up. */
  | { phase: 'starting'; target: EngineChoice }
  | {
      phase: 'connected'
      target: EngineChoice
      /** The page didn't reload: offer to stay on the engine it's on. */
      stuck?: boolean
    }
  | {
      phase: 'failed'
      target: EngineChoice
      message: string
      /** A stopped iii Cloud computer: the overlay offers to start it. */
      startable?: boolean
      /** Its iii Cloud computer was deleted: the overlay offers to remove it. */
      gone?: boolean
      /** The engine this switch was to take out of the list. */
      removing?: string
      /** What it was to take along. */
      carry?: Carry
    }

let state: SwitchState = { phase: 'idle' }
const listeners = new Set<() => void>()

function set(next: SwitchState) {
  state = next
  for (const listener of [...listeners]) listener()
}

export function getSwitchState(): SwitchState {
  return state
}

export function subscribeSwitch(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function useEngineSwitch(): SwitchState {
  return useSyncExternalStore(subscribeSwitch, getSwitchState, getSwitchState)
}

/**
 * The switch in flight. Every await re-checks it: a cancelled or newer
 * switch makes an older one's late answers change nothing.
 */
let operation = 0

/** Undo a switch whose reload never came, back to the engine in use. */
let undoConnected: (() => void) | null = null

/** Load the page on the engine that was checked, if it still is that one. */
let finishConnected: (() => void) | null = null

/** Yes to the question of a switch: remember it, and go on. */
export function confirmSwitch(): void {
  if (state.phase !== 'asking') return
  const { target, options } = state
  const now = loadSavedEngines().find((e) => e.id === target.id)
  // The yes is for the address that was shown. Another one is asked for anew.
  if (now && now.url === target.saved?.url && !sayYes(now)) {
    const { removing, carry } = options
    set({
      phase: 'failed',
      target,
      message: NOT_SAVED,
      ...(removing ? { removing } : {}),
      ...(carry ? { carry } : {}),
    })
    return
  }
  void switchEngine(target, options)
}

/** Leave a failed switch or a question, or stop waiting for a computer to start. */
export function cancelSwitch(): void {
  if (state.phase === 'asking') sayNo(state.target.id)
  if (
    state.phase === 'failed' ||
    state.phase === 'starting' ||
    state.phase === 'asking' ||
    (state.phase === 'checking' && state.carry)
  ) {
    operation++
    stopCarrying?.()
    set({ phase: 'idle' })
  }
}

/**
 * The page didn't reload onto the new engine (the person kept unsaved
 * edits): put this tab's choice back and let them carry on here.
 */
export function stayAfterSwitch(): void {
  if (state.phase !== 'connected') return
  operation++
  undoConnected?.()
  undoConnected = null
  finishConnected = null
  set({ phase: 'idle' })
}

/** The reload a switch ends with, also from the overlay's button. */
export function finishSwitch(): void {
  if (state.phase === 'connected') finishConnected?.()
}

let reloadPage = () => window.location.reload()

/** For the next load only: this page doesn't act on it. */
function setHash(hash: string): void {
  window.history.replaceState(
    window.history.state,
    '',
    `${window.location.pathname}${window.location.search}${hash}`,
  )
}

/** Test seam. */
export function __setReloadForTests(reload: (() => void) | null) {
  reloadPage = reload ?? (() => window.location.reload())
}

/** Load the page again on the engine it is on, after its address changed. */
export function reloadEngine(name: string): void {
  markArriving(name)
  reloadPage()
}

/** How often, and how long, a computer that is starting is read. */
export const COMPUTER_POLL_MS = 3_000
export const COMPUTER_START_LIMIT_MS = 5 * 60_000

let cloudApi = cloud
let sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms))

/** Test seam. */
export function __setCloudForTests(
  next: Partial<typeof cloud> | null,
  wait?: (ms: number) => Promise<void>,
) {
  cloudApi = next ? { ...cloud, ...next } : cloud
  sleep = wait ?? ((ms) => new Promise<void>((r) => setTimeout(r, ms)))
}

export function cloudMessage(error: unknown): string {
  return error instanceof CloudError
    ? error.text
    : 'iii Cloud couldn’t answer. Try again.'
}

/** Why a call about `target`'s computer failed, as the overlay says it. */
function cloudFailure(target: EngineChoice, error: unknown): SwitchState {
  if (computerGone(error)) {
    markComputerGone(target.id)
    return {
      phase: 'failed',
      target,
      message: `${target.name} was deleted in iii Cloud.`,
      gone: true,
    }
  }
  return { phase: 'failed', target, message: cloudMessage(error) }
}

/**
 * Whether the computer behind `saved` is up, after starting it if `start`.
 * `null` when it is; otherwise the failed state to show.
 */
async function computerReady(
  target: EngineChoice,
  ref: NonNullable<SavedEngine['cloud']>,
  start: boolean,
  live: () => boolean,
): Promise<SwitchState | null> {
  const gone: SwitchState = { phase: 'idle' }
  let c: CloudComputer
  try {
    c = start
      ? await cloudApi.power(ref.team, ref.computer, 'start')
      : await cloudApi.computer(ref.team, ref.computer)
  } catch (error) {
    if (!live()) return gone
    return cloudFailure(target, error)
  }
  if (!live()) return gone
  if (c.state === 'running') return null
  if (!computerSettling(c.state) || c.state === 'stopping') {
    if (c.state === 'stopping' && start) {
      // Stopping first, then up: read again until it settles.
    } else {
      return {
        phase: 'failed',
        target,
        message:
          c.state === 'failed'
            ? `${target.name} failed${c.failure?.message ? `: ${c.failure.message}` : ''}. Start it again to switch.`
            : `${target.name} is stopped. Start it to switch.`,
        startable: c.can?.operate !== false,
      }
    }
  }
  set({ phase: 'starting', target })
  const until = Date.now() + COMPUTER_START_LIMIT_MS
  while (Date.now() < until) {
    await sleep(COMPUTER_POLL_MS)
    if (!live()) return gone
    try {
      c = await cloudApi.computer(ref.team, ref.computer)
    } catch (error) {
      if (!live()) return gone
      return cloudFailure(target, error)
    }
    if (!live()) return gone
    if (c.state === 'running') return null
    if (c.state === 'stopped' && start) {
      try {
        c = await cloudApi.power(ref.team, ref.computer, 'start')
      } catch (error) {
        if (!live()) return gone
        return cloudFailure(target, error)
      }
      if (!live()) return gone
    } else if (!computerSettling(c.state) && c.state !== 'stopping') {
      return {
        phase: 'failed',
        target,
        message:
          c.state === 'failed' && c.failure?.message
            ? `${target.name} failed: ${c.failure.message}`
            : `${target.name} didn’t start.`,
        startable: true,
      }
    }
  }
  return {
    phase: 'failed',
    target,
    message: `${target.name} is taking long to start. Try again in a minute.`,
    startable: true,
  }
}

/**
 * Why the saved engine `id` is no longer the one `checked`: another tab
 * removed it, switched it off, or gave it another address, token or
 * namespace. `null` while it is.
 */
function changedMeanwhile(
  id: string,
  checked: SavedEngine | undefined,
): string | null {
  const now = loadSavedEngines().find((e) => e.id === id)
  if (!now || !checked) return 'This engine was removed in another tab.'
  if (now.off) {
    return `${engineChoice(now).name} is switched off. Switch it on in Settings › Engines.`
  }
  return editedElsewhere(checked, now)
    ? 'This engine was changed in another tab. Try again.'
    : null
}

/**
 * Move this tab onto `target`: check it, then save the choice and reload.
 * A failed check leaves this tab where it is and says why. An iii Cloud
 * computer must be running first; `start` starts a stopped one. `removing`
 * is the saved engine this tab is on and is leaving for good: it is dropped
 * only once the switch succeeds, so a failed one leaves it in place.
 *
 * One that isn't on this machine is asked about before it is opened for the
 * first time (`confirmSwitch`, `cancelSwitch`). `carry` goes along: it is
 * written over there after that and after the check, and this page keeps its
 * own until it is gone.
 */
export async function switchEngine(
  target: EngineChoice,
  { start = false, removing, carry }: SwitchOptions = {},
): Promise<void> {
  if (
    state.phase === 'checking' ||
    state.phase === 'starting' ||
    state.phase === 'connected'
  ) {
    return
  }
  const mine = ++operation
  const live = () => operation === mine
  /** "Try again" goes on with what was asked, all of it. */
  const fail = (message: string) =>
    set({
      phase: 'failed',
      target,
      message,
      ...(removing ? { removing } : {}),
      ...(carry ? { carry } : {}),
    })
  const checking = () =>
    set({ phase: 'checking', target, ...(carry ? { carry } : {}) })
  if (start) set({ phase: 'starting', target })
  else checking()
  const saved: SavedEngine | undefined = target.home
    ? undefined
    : loadSavedEngines().find((e) => e.id === target.id)
  if (!target.home) {
    const problem = changedMeanwhile(target.id, saved)
    if (problem) {
      fail(problem)
      return
    }
  }
  if (saved && !mayOpen(saved)) {
    // Its address as it is saved now, not as the caller knew it.
    set({
      phase: 'asking',
      target: engineChoice(saved),
      options: { start, removing, carry },
    })
    return
  }
  if (saved?.cloud) {
    const blocked = await computerReady(target, saved.cloud, start, live)
    if (!live()) return
    if (blocked) {
      if (blocked.phase === 'failed') {
        set({ ...blocked, ...(carry ? { carry } : {}) })
      }
      return
    }
    checking()
  }
  const result = await checkEngine(saved ?? HOME_ENGINE_ID)
  if (!live() || getSwitchState().phase !== 'checking') return
  if (!result.ok) {
    fail(result.message)
    return
  }
  /** The entry that was checked: the page loads this one or none. */
  let approved = saved
  if (saved) {
    // Found now and not pinned: remember where its project runs. Another tab
    // may have found the same just before.
    const { namespace } = result
    const found =
      !saved.namespace && namespace ? { ...saved, namespace } : undefined
    const problem = changedMeanwhile(saved.id, saved)
    if (problem && !(found && !changedMeanwhile(saved.id, found))) {
      fail(problem)
      return
    }
    if (found) {
      // On the newest entry: its name or icon may have changed.
      const now = loadSavedEngines().find((e) => e.id === saved.id) ?? saved
      if (!upsertSavedEngine({ ...now, namespace })) {
        fail(NOT_SAVED)
        return
      }
      approved = found
    }
  }
  let leaveNothing = () => {}
  const before = window.location.hash
  if (carry) {
    const engine = approved ?? HOME_ENGINE_ID
    let { namespace } = result
    const stop = new AbortController()
    stopCarrying = () => stop.abort()
    leaveNothing = () => {
      window.removeEventListener('pagehide', carry.left)
      if (window.location.hash === carry.hash) setHash(before)
      undoing.set(
        carry,
        onEngine(engine, namespace, carry.undo).catch(() => undefined),
      )
    }
    try {
      // The check's guess is enough to look, not to write: several projects
      // can share the home engine.
      if (!approved) namespace = await deps.homeNamespace()
      await undoing.get(carry)
      await onEngine(engine, namespace, carry.write, stop.signal)
    } catch (error) {
      leaveNothing()
      if (!live()) return
      const why = error instanceof Error ? error.message : String(error)
      fail(`What you wrote is still here. ${why}`)
      return
    }
    if (!live()) {
      leaveNothing()
      return
    }
  }
  const takeBack = rememberChoice(bootEngineId())
  if (!setActiveEngine(target.id)) {
    leaveNothing()
    fail(
      'This browser wouldn’t save the choice (private mode or full storage), so a reload would stay here.',
    )
    return
  }
  const place = loadSavedEngines().findIndex((e) => e.id === removing)
  const dropped = loadSavedEngines()[place]
  if (dropped && !removeSavedEngine(dropped.id)) {
    takeBack(target.id)
    leaveNothing()
    fail(NOT_SAVED)
    return
  }
  let leaving = false
  undoConnected = () => {
    // A reload that is only late would take what is still here with it.
    if (carry && leaving) window.stop()
    if (dropped) restoreSavedEngine(dropped, place)
    takeBack(target.id)
    takeArriving()
    leaveNothing()
  }
  finishConnected = () => {
    const problem =
      (approved && changedMeanwhile(approved.id, approved)) ||
      (carry?.changed()
        ? 'You added something meanwhile. Try again to take it along.'
        : null)
    if (problem) {
      undoConnected?.()
      undoConnected = null
      finishConnected = null
      fail(problem)
      return
    }
    // Its keys go on the next load, once this page stops writing them.
    if (dropped) forgetEngineStorageLater(dropped.id)
    // Not before: a reload that never comes leaves the person here with it.
    if (carry) {
      window.addEventListener('pagehide', carry.left, { once: true })
      setHash(carry.hash)
    }
    leaving = true
    reloadPage()
  }
  markArriving(target.name)
  set({ phase: 'connected', target })
  setTimeout(() => {
    if (!live()) return
    finishSwitch()
    // Still here a while later: the reload was refused or is stuck.
    setTimeout(() => {
      if (live() && state.phase === 'connected') {
        set({ phase: 'connected', target, stuck: true })
      }
    }, ENGINE_RELOAD_STUCK_MS)
  }, ENGINE_SWITCH_SETTLE_MS)
}

/** Test seam. */
export function __resetSwitchForTests() {
  stopCarrying = null
  operation++
  undoConnected = null
  finishConnected = null
  set({ phase: 'idle' })
}
