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
import { useChatCapabilities } from '@/lib/chat-capabilities'
import { type GlobalWorktrees, parseGlobalWorktrees } from '@/lib/chat-worktree'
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

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

const getState = () => state

function parseProjectsFolder(
  settings: ChatSettings | null,
): string | null | undefined {
  if (!settings || !('projects_folder' in settings)) return undefined
  const folder = settings.projects_folder
  return typeof folder === 'string' && folder ? folder : null
}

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
  /** New chats in git worktrees; null until read, and on a harness without it. */
  worktrees: GlobalWorktrees | null
  /** Change it; a rejection is thrown back with the shown value restored. */
  setWorktrees: (patch: Partial<GlobalWorktrees>) => Promise<void>
  /** Where clones and new projects go (`projects_folder`): null is the home
   *  folder; undefined until read, and on a harness without it. */
  projectsFolder: string | null | undefined
  setProjectsFolder: (folder: string | null) => Promise<void>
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
      worktrees: parseGlobalWorktrees(current.settings),
      setWorktrees: async (patch: Partial<GlobalWorktrees>) => {
        const before = current.settings
        const change = {
          ...(patch.newChats === undefined
            ? {}
            : { new_chats: patch.newChats }),
          ...(patch.fromRemote === undefined
            ? {}
            : { from_remote: patch.fromRemote }),
        }
        if (before) {
          const shown = before.worktrees as Record<string, unknown> | undefined
          set({ ...before, worktrees: { ...shown, ...change } })
        }
        try {
          set(await setChatSettings({ worktrees: change }))
        } catch (err) {
          // Only this setting: another one may have changed meanwhile.
          if (state.settings)
            set({ ...state.settings, worktrees: before?.worktrees })
          throw err
        }
      },
      projectsFolder: parseProjectsFolder(current.settings),
      setProjectsFolder: async (folder: string | null) => {
        set(await setChatSettings({ projects_folder: folder }))
      },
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
