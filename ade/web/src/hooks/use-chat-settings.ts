/**
 * The harness's chat settings (`harness::chat-settings::*`, chat-projects
 * §1.2.5) for the whole tab: read once when the engine has them, kept current
 * by `harness::chat-settings::on-changed`, written as a server-side merge.
 * Phase 1 reads `descriptions.agent_writes` (Session descriptions); phase 3
 * the global `autocompact` (Settings › Chat › Auto-compact, §3.3.1);
 * claude-code-skip-permissions §1 `claude_code.skip_permissions` (Settings ›
 * Chat › Skip permission prompts); `tools`, the skills and MCP servers that
 * are off in every project (Settings › Chat › Skills and servers).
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
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import {
  type ClaudeCodeSettings,
  parseClaudeCodeSettings,
  skipPermissionsPatch,
} from '@/lib/skip-permissions'
import {
  parseToolSwitches,
  type ToolSwitches,
  type ToolsPatch,
} from '@/lib/tool-switches'

interface State {
  settings: ChatSettings | null
  /** They were never read, and the last try failed. */
  failed: boolean
}

const WATCH_FN = 'ade::chat-settings-watch'
let state: State = { settings: null, failed: false }
let active = false
let off: (() => void)[] = []
const listeners = new Set<() => void>()

function set(settings: ChatSettings | null, failed = false): void {
  state = { settings, failed }
  for (const listener of listeners) listener()
}

async function read(): Promise<void> {
  try {
    set(await getChatSettings())
  } catch {
    // Keep the last answer; without one, say so.
    if (active && !state.settings) set(null, true)
  }
}

function retry(): void {
  if (!state.settings) set(null)
  void read()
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

/* ── claude_code.skip_permissions (claude-code-skip-permissions §1) ── */

/** The settings with `claude_code.skip_permissions` set, the rest as they are. */
function withSkip(settings: ChatSettings, on: boolean): ChatSettings {
  const claudeCode =
    settings.claude_code &&
    typeof settings.claude_code === 'object' &&
    !Array.isArray(settings.claude_code)
      ? (settings.claude_code as Record<string, unknown>)
      : {}
  return { ...settings, claude_code: { ...claudeCode, skip_permissions: on } }
}

/** The latest switch change; an earlier one that ends after it is ignored. */
let skipRequest = 0

/**
 * Write the switch: shown at once, then the harness's merged answer. Only
 * the latest change writes its answer or rolls back. A rollback touches
 * `claude_code.skip_permissions` alone, so a change another device made to
 * another setting meanwhile stays, and the harness is read again to settle
 * what an overlapping earlier change may have left.
 */
async function setSkipPermissions(on: boolean): Promise<void> {
  const seq = ++skipRequest
  const was = parseClaudeCodeSettings(state.settings)?.skipPermissions
  if (state.settings) set(withSkip(state.settings, on))
  try {
    const answer = await setChatSettings(skipPermissionsPatch(on))
    if (seq === skipRequest) set(answer)
  } catch (err) {
    if (seq === skipRequest) {
      if (state.settings && was !== undefined) {
        set(withSkip(state.settings, was))
      }
      void getChatSettings().then(
        (settings) => {
          if (seq === skipRequest) set(settings)
        },
        () => {
          // keep the rolled-back value
        },
      )
    }
    throw err
  }
}

async function setTools(patch: ToolsPatch): Promise<void> {
  set(await setChatSettings({ tools: patch }))
}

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
  /** The settings were never read, and the last try failed: `retry` reads again. */
  failed: boolean
  retry: () => void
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
  /** What is off in every project whose own switches don't say otherwise. */
  tools: ToolSwitches
  /** Switch the names in `patch`; the shown value changes once it is saved. */
  setTools: (patch: ToolsPatch) => Promise<void>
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
      failed: current.failed,
      retry,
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
      tools: parseToolSwitches(current.settings?.tools),
      setTools,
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
  skipRequest = 0
  set(null)
}
