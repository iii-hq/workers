/**
 * The harnesses that can run a conversation (chat harnesses, workers
 * `tech-specs/2026-12-chat-harnesses`): the agent loop, its tools and its
 * sign-in. `harness::harnesses::list` names them, `iii` (the `harness`
 * worker's own loop) first and the default; each agent worker that describes
 * itself (`<ns>::harness::describe`) follows. Part 1 of the project ships
 * with iii as the only harness on a real engine.
 *
 * An engine without the catalogue (`harness::harnesses::list` absent) has iii
 * alone: no chip, no marks, no Settings section, and the composer keeps every
 * control (`useChatCapabilities().harnesses`).
 *
 * One store for the whole tab. The catalogue is read when the engine has it,
 * then again whenever the selector opens or Settings › Harnesses shows (the
 * harness calls every describe function on each read, so a worker that
 * registered or left since shows or goes). A failed read keeps the last answer.
 */
import { useEffect, useSyncExternalStore } from 'react'
import { getIiiClient } from '@/lib/iii-client'
import { normalizeProviderIconSvg } from '@/lib/provider-icon'
import type { SessionMeta } from '@/lib/sessions/types'

/** The harness a session without one runs on (D6), and the catalogue's default. */
export const DEFAULT_HARNESS_ID = 'iii'

export const HARNESS_LIST_FN = 'harness::harnesses::list'

/** Whether a harness can run a new conversation now (`detail` says what to do otherwise). */
export type HarnessState = 'ready' | 'sign_in' | 'install' | 'soon'

/** The composer controls a harness takes (D10). */
export interface HarnessCapabilities {
  /** The model picker, from `harness::harnesses::models`. */
  model: boolean
  /** The reasoning-effort control. */
  effort: boolean
  /** The agent profile picker (profiles and kits hold only on iii, D2). */
  profiles: boolean
  /** Attaching files and images. */
  attachments: boolean
  /**
   * Its agent reads `@attachment(id="…")` in a message's words as the file's
   * name (`lib/attachments/marks.ts`). A worker that leaves it out would hand
   * the mark on as it is written.
   */
  attachment_mentions?: boolean
  /**
   * `/compact` in the composer: iii runs it as its compaction; another
   * harness gets it as its turn's message, and its agent compacts (H21).
   */
  compact: boolean
  /** Stopping a running turn. */
  stop: boolean
  /** A chat can leave this harness (`harness::switch`). */
  switch_from: boolean
  /** A chat can enter this harness. */
  switch_to: boolean
  /**
   * It reports a conversation's background shells and monitors through
   * `<id>::background::{list, read, stop, on-changed}` (H26): the tray, the
   * chips and the monitor cards, when the engine has those four functions.
   */
  background: boolean
}

export interface HarnessEntry {
  id: string
  name: string
  description: string
  /** The worker that runs it (`harness` for iii). */
  worker: string
  state: HarnessState
  /** What to do about the state ("Run claude login on this computer"). */
  detail?: string
  /**
   * The provider mark that stands for the harness (`claude-code`): it runs
   * that provider's agent. Drawn in its brand colour when this console
   * carries it.
   */
  mark?: string
  /** The harness's own mark, one monochrome `<svg>`, for a mark this console doesn't carry. */
  icon_svg?: string
  capabilities: HarnessCapabilities
  /** What iii's hooks do in its chats. Absent from an engine that doesn't say. */
  hooks?: HarnessHooks
}

export interface HarnessHooks {
  /** Refuse its calls: each one, or only those it asks permission for. */
  refuse?: 'every' | 'asked'
  /** Add to what its agent reads with a message. */
  add: boolean
  /** Hear of each call that ended. */
  hear: boolean
}

export interface HarnessCatalog {
  /** The harness a new conversation starts on. */
  default: string
  harnesses: HarnessEntry[]
}

export const ALL_HARNESS_CAPABILITIES: HarnessCapabilities = {
  model: true,
  effort: true,
  profiles: true,
  attachments: true,
  compact: true,
  stop: true,
  // A worker that omits them cannot switch.
  switch_from: false,
  switch_to: false,
  // Only a harness that declares it has background work to show (H26).
  background: false,
}

/** A row's `hooks`: by point, what a hook may answer there (`can`). */
function hooksOf(value: unknown): HarnessHooks {
  const points = (value && typeof value === 'object' ? value : {}) as Record<
    string,
    { can?: unknown; only_when_asked?: unknown } | null | undefined
  >
  const answers = (point: string) => {
    const can = points[point]?.can
    return Array.isArray(can) && can.length > 0
  }
  const asked = points.pre_call?.only_when_asked === true
  return {
    ...(answers('pre_call') ? { refuse: asked ? 'asked' : 'every' } : {}),
    add: answers('pre_prompt'),
    hear: Array.isArray(points.post_call?.can),
  }
}

/**
 * iii as an engine without the catalogue has it: its own loop, every
 * control. Also the catalogue's first row until the first read answers.
 */
export const BUILT_IN_HARNESS: HarnessEntry = {
  id: DEFAULT_HARNESS_ID,
  name: 'iii',
  description: 'Built in: any model, your functions and agents',
  worker: 'harness',
  state: 'ready',
  capabilities: ALL_HARNESS_CAPABILITIES,
}

export const BUILT_IN_CATALOG: HarnessCatalog = {
  default: DEFAULT_HARNESS_ID,
  harnesses: [BUILT_IN_HARNESS],
}

const STATES = new Set<HarnessState>(['ready', 'sign_in', 'install', 'soon'])

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

/** A provider id, shaped like a worker name (H3). */
const MARK_ID = /^[a-z][a-z0-9-]{0,63}$/

function markOf(value: unknown): string | undefined {
  const mark = text(value)
  return mark && MARK_ID.test(mark) ? mark : undefined
}

function iconSvgOf(value: unknown): string | undefined {
  return typeof value === 'string' && normalizeProviderIconSvg(value)
    ? value.trim()
    : undefined
}

function capabilitiesOf(value: unknown): HarnessCapabilities {
  const row =
    value && typeof value === 'object' ? (value as Record<string, unknown>) : {}
  return {
    model: row.model === true,
    effort: row.effort === true,
    profiles: row.profiles === true,
    attachments: row.attachments === true,
    ...(row.attachment_mentions === true ? { attachment_mentions: true } : {}),
    compact: row.compact === true,
    stop: row.stop === true,
    switch_from: row.switch_from === true,
    switch_to: row.switch_to === true,
    background: row.background === true,
  }
}

/**
 * The rows of a `harness::harnesses::list` answer. A row without an id is
 * left out, an unknown state reads as `soon` (a newer harness's state this
 * console can't act on), a missing control as unsupported, and a `mark` or
 * `icon_svg` this console can't use as absent. The default is the answer's,
 * else iii.
 */
export function parseHarnessCatalog(response: unknown): HarnessCatalog {
  const body =
    response && typeof response === 'object'
      ? (response as Record<string, unknown>)
      : {}
  const harnesses: HarnessEntry[] = []
  let saysHooks = false
  const seen = new Set<string>()
  if (Array.isArray(body.harnesses)) {
    for (const raw of body.harnesses) {
      if (!raw || typeof raw !== 'object') continue
      const row = raw as Record<string, unknown>
      const id = text(row.id)
      if (!id || seen.has(id)) continue
      seen.add(id)
      const state = text(row.state)
      const mark = markOf(row.mark)
      const iconSvg = iconSvgOf(row.icon_svg)
      harnesses.push({
        id,
        name: text(row.name) ?? id,
        description: text(row.description) ?? '',
        worker: text(row.worker) ?? id,
        state:
          state && STATES.has(state as HarnessState)
            ? (state as HarnessState)
            : 'soon',
        ...(text(row.detail) ? { detail: text(row.detail) } : {}),
        ...(mark ? { mark } : {}),
        ...(iconSvg ? { icon_svg: iconSvg } : {}),
        capabilities: capabilitiesOf(row.capabilities),
        hooks: hooksOf(row.hooks),
      })
      // iii's own row always has them, so a list without is an older one's.
      saysHooks ||= !!row.hooks
    }
  }
  if (!saysHooks) for (const entry of harnesses) delete entry.hooks
  if (harnesses.length === 0) return BUILT_IN_CATALOG
  return { default: text(body.default) ?? DEFAULT_HARNESS_ID, harnesses }
}

/** The harness a session runs on: its own, else the agent that made it, else iii (D6). */
export function sessionHarnessId(
  meta: Pick<SessionMeta, 'harness' | 'metadata'>,
): string | undefined {
  const own = text(meta.harness)
  if (own) return own
  return text(meta.metadata?.agent)
}

/** The harness a conversation runs on, `iii` when it names none. */
export function conversationHarnessId(conversation: {
  harness?: string
}): string {
  return conversation.harness || DEFAULT_HARNESS_ID
}

/**
 * The catalogue's row for `id`. A harness the catalogue doesn't list (a
 * session a worker that no longer describes itself made) reads as its id,
 * with every control: what the Chat did with it before harnesses.
 */
export function harnessEntry(
  catalog: HarnessCatalog,
  id: string,
): HarnessEntry {
  const own = catalog.harnesses.find((h) => h.id === id)
  if (own) return own
  if (id === DEFAULT_HARNESS_ID) return BUILT_IN_HARNESS
  return {
    id,
    name: id,
    description: '',
    worker: id,
    state: 'ready',
    capabilities: ALL_HARNESS_CAPABILITIES,
  }
}

/**
 * What the hooks a person set in iii can do in the chats another harness runs;
 * nothing to say of iii's own, and of an engine that doesn't tell. A hook
 * about calls is asked and told there only if its `harnesses` name the harness,
 * so the line doesn't say that every hook is.
 */
export function harnessHooksLine(entry: HarnessEntry): string | undefined {
  if (!entry.hooks || entry.id === DEFAULT_HARNESS_ID) return undefined
  const { refuse, add, hear } = entry.hooks
  const calls = [
    refuse === 'every' && 'can refuse its calls',
    refuse === 'asked' && 'can refuse the calls it asks permission for',
    hear && 'hears when a call ends',
  ].filter(Boolean)
  const adds = 'Your iii hooks can add to what it reads with a message'
  const said: string[] = []
  if (add)
    said.push(calls.length ? `${adds}.` : `${adds}, but not refuse its calls.`)
  if (calls.length) {
    const who = add ? 'One' : 'An iii hook'
    const end = refuse ? '.' : ', but can’t refuse one.'
    said.push(`${who} that names this harness ${calls.join(' and ')}${end}`)
  }
  if (refuse === 'asked')
    said.push('No hook can stop what it runs without asking.')
  return said.join(' ') || 'Your iii hooks don’t reach it.'
}

/** Whether the selector lets a person start a conversation on it. */
export function harnessPickable(entry: HarnessEntry): boolean {
  return entry.state === 'ready'
}

/**
 * Whether `/compact` typed in a conversation on `harnessId` is iii's
 * compaction command: a `command` row, no turn, never queued. Only on iii:
 * another harness that takes it (`capabilities.compact`) gets it as its
 * turn's message like any prompt, so it shows, queues and runs as one
 * (chat harnesses H21).
 */
export function compactIsCommand(
  harnessId: string,
  capabilities: HarnessCapabilities,
): boolean {
  return harnessId === DEFAULT_HARNESS_ID && capabilities.compact
}

/**
 * Why a started chat can't switch to `target` (null: it can). Reads the
 * catalogue directly, never `sessionHarnessId` (legacy fallback) or
 * `harnessEntry` (every control for an unknown id).
 */
export function harnessSwitchBlock(
  catalog: HarnessCatalog,
  chat: {
    harness?: string
    legacyHarness?: boolean
    parentId?: string
    idle: boolean
  },
  target: HarnessEntry,
): string | null {
  if (
    !chat.harness ||
    chat.harness === DEFAULT_HARNESS_ID ||
    chat.legacyHarness ||
    chat.parentId
  )
    return 'This chat can’t switch yet'
  // Not listed means a disabled or removed agent, which may leave.
  const source = catalog.harnesses.find((h) => h.id === chat.harness)
  if (source && !source.capabilities.switch_from)
    return `${source.name} can’t hand this chat over`
  if (!chat.idle) return 'Wait for the current turn to finish'
  if (!target.capabilities.switch_to)
    return `${target.name} can’t take over a chat yet`
  return null
}

/** The state as the selector and Settings show it. */
export function harnessStateLabel(
  entry: HarnessEntry,
  defaultId: string,
): string {
  switch (entry.state) {
    case 'ready':
      return entry.id === defaultId ? 'Default' : 'Ready'
    case 'sign_in':
      return 'Sign in'
    case 'install':
      return 'Install'
    default:
      return 'Soon'
  }
}

// ── The store ───────────────────────────────────────────────────────────────

let current: HarnessCatalog = BUILT_IN_CATALOG
let read = false
let frozen = false
let readSeq = 0
let inflight: Promise<HarnessCatalog> | null = null
const listeners = new Set<() => void>()

function set(next: HarnessCatalog): void {
  if (JSON.stringify(next) === JSON.stringify(current)) {
    read = true
    return
  }
  current = next
  read = true
  for (const listener of listeners) listener()
}

/**
 * Read the catalogue now; a newer read wins and a failed one keeps the last
 * answer. A read in flight is shared, unless `fresh`: then a read starts
 * after it, for an answer newer than a change just made.
 */
export function refreshHarnessCatalog(fresh = false): Promise<HarnessCatalog> {
  if (frozen) return Promise.resolve(current)
  if (inflight)
    return fresh ? inflight.then(() => refreshHarnessCatalog()) : inflight
  const seq = ++readSeq
  inflight = (async () => {
    try {
      const client = await getIiiClient()
      const response = await client.call(HARNESS_LIST_FN, {})
      if (seq === readSeq && !frozen) set(parseHarnessCatalog(response))
    } catch {
      // keep the last known answer
    } finally {
      inflight = null
    }
    return current
  })()
  return inflight
}

export function getHarnessCatalog(): HarnessCatalog {
  return current
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/**
 * The catalogue. `enabled` is the engine's `harnesses` capability: without
 * it nothing is read and the answer is iii alone.
 */
export function useHarnessCatalog(enabled: boolean): HarnessCatalog {
  useEffect(() => {
    if (enabled && !read) void refreshHarnessCatalog()
  }, [enabled])
  const catalog = useSyncExternalStore(
    subscribe,
    getHarnessCatalog,
    getHarnessCatalog,
  )
  return enabled ? catalog : BUILT_IN_CATALOG
}

/** Tests and stories: pin an answer (no engine reads until reset). */
export function setHarnessCatalogForTests(next: HarnessCatalog | null): void {
  readSeq++
  inflight = null
  if (next === null) {
    frozen = false
    read = false
    current = BUILT_IN_CATALOG
  } else {
    frozen = true
    read = true
    current = next
  }
  for (const listener of listeners) listener()
}
