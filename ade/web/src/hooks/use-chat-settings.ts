/**
 * The harness's chat settings (`harness::chat-settings::*`, chat-projects
 * §1.2.5) for the whole tab: read once when the engine has them, kept current
 * by `harness::chat-settings::on-changed`, written as a server-side merge.
 * Phase 1 reads `descriptions.agent_writes` (Session descriptions); phase 3
 * the global `autocompact` (Settings › Chat › Auto-compact, §3.3.1);
 * claude-code-skip-permissions §1 `claude_code.skip_permissions` (Settings ›
 * Chat › Skip permission prompts).
 */
import { useEffect, useMemo, useSyncExternalStore } from 'react'
import {
  type GlobalAutocompact,
  parseGlobalAutocompact,
} from '@/lib/autocompact'
import {
  CHAT_SETTINGS_CHANGED_FUNCTION_ID,
  type ChatSettings,
  getChatSettings,
  parseChatSettings,
  setChatSettings,
} from '@/lib/backend/projects'
import {
  type BackgroundSummary,
  parseBackgroundSummary,
} from '@/lib/background-summary'
import { useChatCapabilities } from '@/lib/chat-capabilities'
import {
  type ClaudeAutoCompact,
  parseClaudeAutoCompact,
} from '@/lib/claude-auto-compact'
import { type IdleCompaction, parseIdleCompaction } from '@/lib/idle-compaction'
import { getIiiClient } from '@/lib/iii-client'
import {
  type ClaudeCodeSettings,
  parseClaudeCodeSettings,
  skipPermissionsPatch,
} from '@/lib/skip-permissions'

interface State {
  settings: ChatSettings | null
}

const WATCH_FN = 'ade::chat-settings-watch'
let state: State = { settings: null }
let active = false
let off: (() => void)[] = []
const listeners = new Set<() => void>()

function set(settings: ChatSettings | null): void {
  state = { settings }
  for (const listener of listeners) listener()
}

/** Counts the changes the harness told of. */
let heard = 0

async function read(): Promise<void> {
  try {
    set(await getChatSettings())
  } catch {
    // keep the last answer
  }
}

function start(): void {
  if (active) return
  active = true
  void read()
  void (async () => {
    try {
      const client = await getIiiClient()
      if (!active) return
      const localFnId = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
      off.push(
        client.on(localFnId, (payload: unknown) => {
          const settings = (payload as { settings?: unknown } | null)?.settings
          heard++
          if (settings) set(parseChatSettings(settings))
          else void read()
        }),
      )
      off.push(
        client.observe(
          CHAT_SETTINGS_CHANGED_FUNCTION_ID,
          `${localFnId}::${client.browserId}`,
        ),
      )
    } catch {
      // read once is still right until the next start
    }
  })()
}

function stop(): void {
  if (!active) return
  active = false
  for (const dispose of off) dispose()
  off = []
  set(null)
}

/* ── claude_code.* (claude-code-skip-permissions §1) ── */

function claudeCodeGroup(
  settings: ChatSettings | null,
): Record<string, unknown> {
  const group = settings?.claude_code
  return group && typeof group === 'object' && !Array.isArray(group)
    ? (group as Record<string, unknown>)
    : {}
}

/** The settings with one `claude_code` key set, the rest as they are. */
function withClaudeCode(
  settings: ChatSettings,
  key: string,
  value: unknown,
): ChatSettings {
  return {
    ...settings,
    claude_code: { ...claudeCodeGroup(settings), [key]: value },
  }
}

/** The latest change of each key; an earlier one that ends after it is ignored. */
const claudeCodeRequests = new Map<string, number>()
/** The latest change of any key. */
let claudeCodeRequest = 0

/**
 * Write one key of `claude_code`: shown at once, then the harness's merged
 * answer. Only the key's latest change writes its answer or rolls back. A
 * rollback touches that key alone, so a change another device made to another
 * setting meanwhile stays, and the harness is read again to settle what an
 * overlapping earlier change may have left.
 */
async function setClaudeCode(
  key: string,
  value: unknown,
  patch: Record<string, unknown>,
): Promise<void> {
  const seq = (claudeCodeRequests.get(key) ?? 0) + 1
  claudeCodeRequests.set(key, seq)
  const overall = ++claudeCodeRequest
  const latest = () => claudeCodeRequests.get(key) === seq
  const was = claudeCodeGroup(state.settings)[key]
  if (state.settings) set(withClaudeCode(state.settings, key, value))
  try {
    const answer = await setChatSettings(patch)
    if (overall === claudeCodeRequest) set(answer)
    // Another key's change went out since: this answer may not have it.
    else if (latest() && state.settings) {
      set(withClaudeCode(state.settings, key, claudeCodeGroup(answer)[key]))
    }
  } catch (err) {
    if (latest()) {
      if (state.settings && was !== undefined) {
        set(withClaudeCode(state.settings, key, was))
      }
      void getChatSettings().then(
        (settings) => {
          if (latest()) set(settings)
        },
        () => {
          // keep the rolled-back value
        },
      )
    }
    throw err
  }
}

const setSkipPermissions = (on: boolean): Promise<void> =>
  setClaudeCode('skip_permissions', on, skipPermissionsPatch(on))

const setClaudeAutoCompact = (value: ClaudeAutoCompact): Promise<void> =>
  setClaudeCode('auto_compact', value, { claude_code: { auto_compact: value } })

/** The settings with `change` in the `compaction` group, the rest as it is. */
function withCompaction(
  settings: ChatSettings,
  change: Record<string, unknown>,
): ChatSettings {
  return {
    ...settings,
    compaction: { ...compactionGroup(settings), ...change },
  }
}

function compactionGroup(
  settings: ChatSettings | null,
): Record<string, unknown> {
  const group = settings?.compaction
  return group && typeof group === 'object' && !Array.isArray(group)
    ? (group as Record<string, unknown>)
    : {}
}

/** The latest `compaction` change; an earlier one that ends after it is ignored. */
let compactionRequest = 0
/** Changes on their way, and the group as the harness last had it. */
let compactionPending = 0
let compactionHeld: Record<string, unknown> = {}

/**
 * Write one key of `compaction`, as [`setSkipPermissions`] writes its own. A
 * refusal goes back to what the harness has, never to a change that was
 * itself on its way.
 */
async function setCompaction(key: string, value: unknown): Promise<void> {
  const seq = ++compactionRequest
  const before = heard
  if (compactionPending++ === 0) {
    compactionHeld = compactionGroup(state.settings)
  }
  // What cannot be read leaves what is shown.
  const settle = () =>
    getChatSettings().then(
      (settings) => {
        if (seq === compactionRequest) set(settings)
      },
      () => {},
    )
  if (state.settings) set(withCompaction(state.settings, { [key]: value }))
  try {
    const answer = await setChatSettings({ compaction: { [key]: value } })
    compactionHeld = compactionGroup(answer)
    if (seq !== compactionRequest) return
    // This answer or what was told meanwhile: only the harness knows which is newer.
    if (heard === before) set(answer)
    else await settle()
  } catch (err) {
    if (seq === compactionRequest) {
      if (state.settings) {
        set({ ...state.settings, compaction: compactionHeld })
      }
      void settle()
    }
    throw err
  } finally {
    compactionPending--
  }
}

const setIdleCompaction = (idle: IdleCompaction): Promise<void> =>
  setCompaction('idle', idle)

const setBackgroundSummary = (on: boolean): Promise<void> =>
  setCompaction('background', on)

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const getState = () => state

export interface ChatSettingsApi {
  /** The engine has `harness::chat-settings::*`. */
  available: boolean
  settings: ChatSettings | null
  /**
   * The settings have been read: until then `autocompact` is a placeholder
   * (off), never shown as what applies.
   */
  loaded: boolean
  /** Agents write descriptions (`descriptions.agent_writes`, default true). */
  agentWrites: boolean
  setAgentWrites: (on: boolean) => Promise<void>
  /**
   * The global auto-compact (phase 3); off until the settings are read, and
   * on an engine without it.
   */
  autocompact: GlobalAutocompact
  /**
   * Write the whole global auto-compact. A typed rejection (`bad_tokens`,
   * `bad_instructions`, `bad_setting`, D167) is thrown back with the
   * shown value restored.
   */
  setAutocompact: (next: GlobalAutocompact) => Promise<void>
  /**
   * Claude Code's settings (claude-code-skip-permissions §1): null until the
   * settings are read, and on a harness without them (D8: every control of
   * that project hides).
   */
  claudeCode: ClaudeCodeSettings | null
  /**
   * Turn "Skip permission prompts" on or off
   * (`{claude_code: {skip_permissions}}`). A rejection is thrown back with
   * that key restored (the latest change only).
   */
  setSkipPermissions: (on: boolean) => Promise<void>
  /** Where Claude Code compacts its chats: null as [`claudeCode`] is. */
  claudeAutoCompact: ClaudeAutoCompact | null
  /** A rejection is thrown back with the shown value restored. */
  setClaudeAutoCompact: (value: ClaudeAutoCompact) => Promise<void>
  /**
   * What happens with a long chat its provider no longer has cached: null
   * until the settings are read, and on a harness without it.
   */
  idleCompaction: IdleCompaction | null
  /** A rejection is thrown back with the shown value restored. */
  setIdleCompaction: (idle: IdleCompaction) => Promise<void>
  /**
   * The summary written in the background: null until the settings are read,
   * and on a harness without it.
   */
  backgroundSummary: BackgroundSummary | null
  /** Turn it on or off. A rejection is thrown back with it restored. */
  setBackgroundSummary: (on: boolean) => Promise<void>
}

export function useChatSettings(enabled = true): ChatSettingsApi {
  const caps = useChatCapabilities(enabled)
  const available = caps.chatSettings
  useEffect(() => {
    if (!enabled) return
    if (available) start()
    else if (caps.loaded) stop()
  }, [enabled, available, caps.loaded])
  const current = useSyncExternalStore(subscribe, getState, getState)
  return useMemo(
    () => ({
      available,
      settings: current.settings,
      loaded: current.settings !== null,
      agentWrites: current.settings?.descriptions.agent_writes ?? true,
      setAgentWrites: async (on: boolean) => {
        const before = current.settings
        if (before) {
          set({
            ...before,
            descriptions: { ...before.descriptions, agent_writes: on },
          })
        }
        try {
          set(await setChatSettings({ descriptions: { agent_writes: on } }))
        } catch (err) {
          set(before)
          throw err
        }
      },
      autocompact: parseGlobalAutocompact(current.settings?.autocompact),
      setAutocompact: async (next: GlobalAutocompact) => {
        const before = current.settings
        if (before) set({ ...before, autocompact: next })
        try {
          set(await setChatSettings({ autocompact: next }))
        } catch (err) {
          set(before)
          throw err
        }
      },
      claudeCode: parseClaudeCodeSettings(current.settings),
      setSkipPermissions,
      claudeAutoCompact: parseClaudeAutoCompact(current.settings),
      setClaudeAutoCompact,
      idleCompaction: parseIdleCompaction(current.settings),
      setIdleCompaction,
      backgroundSummary: parseBackgroundSummary(current.settings),
      setBackgroundSummary,
    }),
    [available, current],
  )
}

/** Tests and stories. */
export function seedChatSettingsForTests(settings: ChatSettings | null): void {
  set(settings)
}

/**
 * Tests: stop observing and forget everything, so the next view that asks
 * starts the store (and its `on-changed` subscription) afresh.
 */
export function resetChatSettingsForTests(): void {
  stop()
  claudeCodeRequests.clear()
  compactionRequest = 0
  compactionPending = 0
  set(null)
}
