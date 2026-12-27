/**
 * localStorage persistence for UI affordances ONLY. Conversation transcripts
 * live in the session-manager worker (see hooks/use-conversations.ts); the
 * legacy `iii-chat-conversations` blob is no longer read or written.
 */

import { pinnedDefaultModel } from './pinned-models'

const ACTIVE_KEY = 'iii-chat-active'
const LAST_MODEL_KEY = 'iii-chat-last-model'
const LAST_THINKING_LEVEL_KEY = 'iii-chat-last-thinking-level'
const LAST_SPEED_KEY = 'iii-chat-last-speed'
const DEFAULT_PERMISSION_MODE_KEY = 'iii-default-permission-mode'

export type PermissionMode = 'manual' | 'auto' | 'full'
const PERMISSION_MODES: ReadonlySet<PermissionMode> = new Set([
  'manual',
  'auto',
  'full',
])

function isPermissionMode(v: unknown): v is PermissionMode {
  return typeof v === 'string' && PERMISSION_MODES.has(v as PermissionMode)
}

/** User-level default mode applied to NEW conversations only. */
export function loadDefaultPermissionMode(): PermissionMode {
  try {
    const raw = localStorage.getItem(DEFAULT_PERMISSION_MODE_KEY)
    return isPermissionMode(raw) ? raw : 'manual'
  } catch {
    return 'manual'
  }
}

export function saveDefaultPermissionMode(mode: PermissionMode): void {
  try {
    localStorage.setItem(DEFAULT_PERMISSION_MODE_KEY, mode)
  } catch {
    /* best-effort */
  }
}

const DEFAULT_ALLOWLIST_KEY = 'iii-default-allowlist'

/** User-level allowlist used to seed new conversations' backend state. */
export function loadDefaultAllowlist(): string[] {
  try {
    const raw = localStorage.getItem(DEFAULT_ALLOWLIST_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed.filter(
      (v): v is string => typeof v === 'string' && v.length > 0,
    )
  } catch {
    return []
  }
}

export function saveDefaultAllowlist(list: string[]): void {
  try {
    /* Stable insertion order matters for human review; sort once on write
     * so the list reads consistently across sessions. */
    const unique = Array.from(new Set(list)).sort()
    localStorage.setItem(DEFAULT_ALLOWLIST_KEY, JSON.stringify(unique))
  } catch {
    /* best-effort */
  }
}

export function loadActiveId(): string | null {
  try {
    return localStorage.getItem(ACTIVE_KEY)
  } catch {
    return null
  }
}

export function saveActiveId(id: string | null): void {
  try {
    if (id) localStorage.setItem(ACTIVE_KEY, id)
    else localStorage.removeItem(ACTIVE_KEY)
  } catch {
    /* best-effort */
  }
}

/**
 * What a new chat starts on: the model of the chat the person started (or
 * switched) last, so a provider they chose sticks across new chats. Before
 * there is one, the first slot of the quick menu once they have arranged it
 * (it is badged "default" there).
 */
export function loadLastModel(): string | null {
  try {
    const last = localStorage.getItem(LAST_MODEL_KEY)
    if (last) return last
  } catch {
    /* fall through to the pinned default */
  }
  return pinnedDefaultModel()?.id ?? null
}

export function saveLastModel(id: string | null): void {
  try {
    if (id) localStorage.setItem(LAST_MODEL_KEY, id)
    else localStorage.removeItem(LAST_MODEL_KEY)
  } catch {
    /* best-effort */
  }
}

/** The effort that goes with `loadLastModel`: the last chat's, else the pinned default's. */
export function loadLastThinkingLevel(): string | null {
  try {
    const level = localStorage.getItem(LAST_THINKING_LEVEL_KEY)
    if (level && level.length > 0) return level
  } catch {
    /* fall through to the pinned default */
  }
  return pinnedDefaultModel()?.effort ?? null
}

export function saveLastThinkingLevel(level: string): void {
  try {
    localStorage.setItem(LAST_THINKING_LEVEL_KEY, level)
  } catch {
    /* best-effort */
  }
}

/**
 * The speed new chats start on: the last one chosen, else `null` (callers
 * fall back to standard, so existing users stay on the default route).
 */
export function loadLastSpeed(): string | null {
  try {
    const speed = localStorage.getItem(LAST_SPEED_KEY)
    if (speed && speed.length > 0) return speed
  } catch {
    /* fall through to standard */
  }
  return null
}

export function saveLastSpeed(speed: string): void {
  try {
    localStorage.setItem(LAST_SPEED_KEY, speed)
  } catch {
    /* best-effort */
  }
}

const NEW_CHAT_NO_PROJECT_KEY = 'iii-chat-new-no-project'

/** The person's last pick for a new chat was "No project": the next new chat
    that asks has it marked. It decides nothing by itself. */
export function loadNewChatNoProject(): boolean {
  try {
    return localStorage.getItem(NEW_CHAT_NO_PROJECT_KEY) === '1'
  } catch {
    return false
  }
}

export function saveNewChatNoProject(noProject: boolean): void {
  try {
    if (noProject) localStorage.setItem(NEW_CHAT_NO_PROJECT_KEY, '1')
    else localStorage.removeItem(NEW_CHAT_NO_PROJECT_KEY)
  } catch {
    /* best-effort */
  }
}

const NEW_CHAT_DRAFT_KEY = 'iii-chat-new-draft'
const NEW_CHAT_DRAFT_OWNER_KEY = 'iii-chat-new-draft-owner'
const NEW_CHAT_DRAFT_NO_PROJECT_KEY = 'iii-chat-new-draft-no-project'
const NEW_CHAT_DRAFT_OWN_WORKTREE_KEY = 'iii-chat-new-draft-own-worktree'

/** What was typed in the new chat: a local draft with no session yet, so
    nothing on the server holds it. Kept here to outlive the browser; once
    the chat is sent, its session holds its draft. */
export function loadNewChatDraft(): string {
  try {
    return localStorage.getItem(NEW_CHAT_DRAFT_KEY) ?? ''
  } catch {
    return ''
  }
}

/** The chat it was typed in. */
export function loadNewChatDraftOwner(): string {
  try {
    return localStorage.getItem(NEW_CHAT_DRAFT_OWNER_KEY) ?? ''
  } catch {
    return ''
  }
}

/** The folder that chat gets a worktree of its own from; empty for any other. */
export function loadNewChatDraftOwnWorktree(): string {
  try {
    return localStorage.getItem(NEW_CHAT_DRAFT_OWN_WORKTREE_KEY) ?? ''
  } catch {
    return ''
  }
}

/** `chatId`: the chat it is typed in. `noProject`: that chat was set to "No
    project", and still is when its text comes back. `ownWorktree`: likewise
    the folder of a chat that asked for a worktree of its own. */
export function saveNewChatDraft(
  text: string,
  {
    chatId = '',
    noProject = false,
    ownWorktree = '',
  }: { chatId?: string; noProject?: boolean; ownWorktree?: string } = {},
): void {
  const keep = (key: string, value: string) => {
    if (text && value) localStorage.setItem(key, value)
    else localStorage.removeItem(key)
  }
  try {
    keep(NEW_CHAT_DRAFT_KEY, text)
    keep(NEW_CHAT_DRAFT_OWNER_KEY, chatId)
    keep(NEW_CHAT_DRAFT_NO_PROJECT_KEY, noProject ? '1' : '0')
    keep(NEW_CHAT_DRAFT_OWN_WORKTREE_KEY, ownWorktree)
  } catch {
    /* best-effort */
  }
}

/** For a saved text. One from before this key existed went by the last pick:
    it keeps the one of now, whatever is picked for other chats later. */
export function loadNewChatDraftNoProject(): boolean {
  try {
    const saved = localStorage.getItem(NEW_CHAT_DRAFT_NO_PROJECT_KEY)
    if (saved !== null) return saved === '1'
  } catch {
    return false
  }
  const last = loadNewChatNoProject()
  try {
    localStorage.setItem(NEW_CHAT_DRAFT_NO_PROJECT_KEY, last ? '1' : '0')
  } catch {
    /* best-effort */
  }
  return last
}

const DRAFT_TEXTS_KEY = 'iii-draft-texts'
/** Unsent drafts remembered at most: the newest edits win. */
const MAX_DRAFT_TEXTS = 20

function loadDraftTexts(): Record<string, string> {
  try {
    const raw = localStorage.getItem(DRAFT_TEXTS_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : {}
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed)
      ? Object.fromEntries(
          Object.entries(parsed as Record<string, unknown>).filter(
            (entry): entry is [string, string] => typeof entry[1] === 'string',
          ),
        )
      : {}
  } catch {
    return {}
  }
}

/** What was typed in an unsent draft, by its id: a draft a column brings back after a reload keeps its edits. */
export function loadDraftText(id: string): string | undefined {
  return loadDraftTexts()[id]
}

/** Remember (or, with no text, forget) an unsent draft's text under its id. */
export function saveDraftText(id: string, text: string): void {
  try {
    const { [id]: _previous, ...rest } = loadDraftTexts()
    const next = text ? { ...rest, [id]: text } : rest
    const kept = Object.entries(next).slice(-MAX_DRAFT_TEXTS)
    if (kept.length)
      localStorage.setItem(
        DRAFT_TEXTS_KEY,
        JSON.stringify(Object.fromEntries(kept)),
      )
    else localStorage.removeItem(DRAFT_TEXTS_KEY)
  } catch {
    /* best-effort */
  }
}

const EDGE_ADD_DISCOVERED_KEY = 'iii-edge-add-discovered'

/**
 * Whether the user has ever added a panel through an edge add zone (either
 * side) — gates the first-run affordance: the framed `+` sliver on each
 * edge, its periodic shake and the preview's hint. After discovery the
 * edges are bare and only the split preview answers a dwell or a tap.
 * Existing splits don't count: the default workspace ships with a
 * 2-column tab.
 */
export function loadEdgeAddDiscovered(): boolean {
  try {
    return localStorage.getItem(EDGE_ADD_DISCOVERED_KEY) === '1'
  } catch {
    // Storage unavailable means the flag could never persist — stay quiet
    // rather than nudge on every visit.
    return true
  }
}

export function saveEdgeAddDiscovered(): void {
  try {
    localStorage.setItem(EDGE_ADD_DISCOVERED_KEY, '1')
  } catch {
    /* best-effort */
  }
}
