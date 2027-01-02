/**
 * The harnesses that can run a conversation (chat harnesses, workers
 * `tech-specs/2026-12-chat-harnesses`): the agent loop, its tools and its
 * sign-in. `harness::harnesses::list` names them, `iii` (the `harness`
 * worker's own loop) first and the default; each agent worker that describes
 * itself (`<ns>::harness::describe`) follows. Part 1 of the project ships
 * with iii as the only harness on a real engine.
 *
 * An engine without the catalogue (`harness::harnesses::list` absent) has iii
 * alone: no choice in the model picker, no marks, no Settings section, and the
 * composer keeps every
 * control (`useChatCapabilities().harnesses`).
 *
 * One store for the whole tab. The catalogue is read when the engine has it,
 * then again whenever the selector opens or Settings › Harnesses shows (the
 * harness calls every describe function on each read, so a worker that
 * registered or left since shows or goes). A failed read keeps the last answer.
 */
import { useEffect, useSyncExternalStore } from 'react'
import { agentNames } from '@/lib/conversation-import'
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
}

export interface HarnessCatalog {
  /** The harness a new conversation starts on. */
  default: string
  harnesses: HarnessEntry[]
  /** The harness takes a switch that counts with the chat's next message. An
   *  older one would move the chat at once. */
  switchesWithNextMessage?: true
  /** The names a chat has for agents this list may lack, by harness id
   *  (`useKnownAgents`). */
  names?: Readonly<Record<string, string>>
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
      })
    }
  }
  if (harnesses.length === 0) return BUILT_IN_CATALOG
  return {
    default: text(body.default) ?? DEFAULT_HARNESS_ID,
    harnesses,
    ...(Array.isArray(body.switch_when) &&
    body.switch_when.includes('next_message')
      ? { switchesWithNextMessage: true as const }
      : {}),
  }
}

/** The harness a session runs on: its own, else the agent that made it, else iii (D6). */
export function sessionHarnessId(
  meta: Pick<SessionMeta, 'harness' | 'metadata'>,
): string | undefined {
  const own = text(meta.harness)
  if (own) return own
  return text(meta.metadata?.agent)
}

/** The gate and harness compare the stored id literally, without trimming it. */
export function storedSessionHarness(
  meta: Pick<SessionMeta, 'harness' | 'metadata'>,
): string {
  const agent = meta.metadata?.agent
  return (
    meta.harness || (typeof agent === 'string' && agent) || DEFAULT_HARNESS_ID
  )
}

/** The harness a conversation runs on, `iii` when it names none. */
export function conversationHarnessId(conversation: {
  harness?: string
}): string {
  return conversation.harness || DEFAULT_HARNESS_ID
}

// As named by acp-client/src/builtin.rs.
const KNOWN_NAMES = new Map([
  ...Object.entries(agentNames),
  ['acp-antigravity', 'Antigravity'],
  ['acp-omp', 'omp'],
  ['acp-opencode', 'OpenCode'],
  ['acp-auggie', 'Auggie CLI'],
  ['acp-autohand', 'Autohand Code'],
  ['acp-cline', 'Cline'],
  ['acp-codebuddy', 'Codebuddy Code'],
  ['acp-copilot', 'GitHub Copilot'],
  ['acp-corust', 'Corust Agent'],
  ['acp-crow', 'crow-cli'],
  ['acp-cursor', 'Cursor'],
  ['acp-devin', 'Devin'],
  ['acp-dimcode', 'DimCode'],
  ['acp-dirac', 'Dirac'],
  ['acp-droid', 'Factory Droid'],
  ['acp-gemini', 'Gemini CLI'],
  ['acp-glm-acp', 'GLM ACP Agent'],
  ['acp-goose', 'goose'],
  ['acp-grok', 'Grok Build'],
  ['acp-harn', 'Harn'],
  ['acp-junie', 'Junie'],
  ['acp-kilo', 'Kilo'],
  ['acp-kimchi', 'Kimchi'],
  ['acp-kimi', 'Kimi Code'],
  ['acp-kiro', 'Kiro CLI'],
  ['acp-minimax', 'MiniMax Code'],
  ['acp-pi', 'pi'],
  ['acp-qoder', 'Qoder CLI'],
  ['acp-qwen', 'Qwen Code'],
  ['acp-stakpak', 'Stakpak'],
  ['acp-vibe', 'Mistral Vibe'],
])

/** An agent missing from the catalogue keeps its id if its name is unknown. */
export function harnessNameOf(id: string): string {
  return KNOWN_NAMES.get(id) ?? id
}

/**
 * The ids in a session's `earlier_harnesses`, in its order; a row without an
 * id is left out. `undefined` when there are none, as from a session-manager
 * without the field.
 */
export function sessionEarlierHarnesses(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined
  const ids = value.flatMap((row) => {
    const id = text((row as { harness?: unknown } | null)?.harness)
    return id ? [id] : []
  })
  return ids.length > 0 ? [...new Set(ids)] : undefined
}

/**
 * The harnesses that ran a conversation before the one it runs on now, the
 * one that ran last at the end; empty when it was never handed off.
 */
export function earlierHarnessIds(conversation: {
  harness?: string
  earlierHarnesses?: readonly string[]
}): string[] {
  const current = conversationHarnessId(conversation)
  return (conversation.earlierHarnesses ?? []).filter((id) => id !== current)
}

/**
 * The catalogue's row for `id`. A harness the catalogue doesn't list (a
 * session a worker that no longer describes itself made) uses the chat's recorded
 * name, then a known agent name, then its id, with every control.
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
    name: text(catalog.names?.[id]) ?? harnessNameOf(id),
    description: '',
    worker: id,
    state: 'ready',
    capabilities: ALL_HARNESS_CAPABILITIES,
  }
}

/**
 * The profile a chat works under now. Profiles hold only on iii (D2): a chat
 * that left iii keeps its profile on record, and the agent that has it now
 * takes neither the profile nor its model.
 */
export function profileInUse<Profile>(
  harness: string | undefined,
  profile: Profile | undefined,
): Profile | undefined {
  return !harness || harness === DEFAULT_HARNESS_ID ? profile : undefined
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
  const source = catalog.harnesses.find((h) => h.id === chat.harness)
  if (
    !chat.harness ||
    // A harness worker from before iii's own chats could be handed over.
    (chat.harness === DEFAULT_HARNESS_ID &&
      !source?.capabilities.switch_from) ||
    chat.legacyHarness ||
    chat.parentId
  )
    return 'This chat can’t switch yet'
  // Not listed means a disabled or removed agent, which may leave.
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
  const same = JSON.stringify(next) === JSON.stringify(current)
  if (same && read) return
  if (!same) current = next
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

/** Whether agent profiles hold on it (D2); one nobody knows is taken at its word. */
export const takesProfiles = (catalog: HarnessCatalog, id: string): boolean =>
  catalog.harnesses.find((entry) => entry.id === id)?.capabilities.profiles !==
  false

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

/** Whether the catalogue was read at least once; until then it is iii alone. */
export function useHarnessCatalogRead(): boolean {
  const wasRead = () => read
  return useSyncExternalStore(subscribe, wasRead, wasRead)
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
