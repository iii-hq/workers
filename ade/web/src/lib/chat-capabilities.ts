/**
 * Which chat-projects features this engine has (chat-projects spec §0.2).
 *
 * Every feature turns on only when its function is in the engine's catalogue
 * (`engine::functions::list`). An engine without it keeps today's screens:
 *
 * | Capability       | Function                    | Without it                                   |
 * |------------------|-----------------------------|----------------------------------------------|
 * | `patchMeta`      | `session::patch-meta`       | read-modify-write through `session::set-meta` |
 * | `folders`        | `harness::folders::list`    | the old `harness::projects::*` folder catalogue |
 * | `projects`       | `harness::projects::create` | no projects UI; the list groups by folder     |
 * | `cloneProjects` | `harness::projects::clone`    | "Git URL" and the services say the harness needs an update |
 * | `createNewProjects` | `harness::projects::create-new` | "New project" says the same             |
 * | `cloneRepositories` | `shell::repository::clone` | "Git URL" says the IDE worker needs an update |
 * | `cloneWithAccount` | `shell::repository::clone-with-account` | GitHub clones with this computer's Git sign-in |
 * | `createRepositories` | `shell::repository::create` | "New project" says the same               |
 * | `repositorySources` | `<worker>::repo::view`   | GitHub and GitLab clone by address; no row for another service |
 * | `createWorktrees` | `shell::worktree::create`  | a new chat offers no worktree of its own                           |
 * | `setDescription` | `harness::set-description`  | no Session descriptions setting               |
 * | `contextItems`   | `harness::context-items`    | the pane parses the loaded transcript         |
 * | `links`          | `harness::link`             | no "Link" button; links are shown, not written |
 * | `chatSettings`   | `harness::chat-settings::get` | no Auto-compact or Claude Code settings     |
 * | `sideChats`      | `harness::side-chat::open`  | the ADE's own client-side fork, one per chat  |
 * | `harnessRetry`   | `harness::retry`            | today's Claude Code screens (phase 4)         |
 * | `tmuxAccounts`   | `tmux::accounts::list`      | "Install tmux" (with `harnessRetry`)          |
 * | `tmuxCredential` | `tmux::accounts::credential`| "Update tmux" (with the two above)            |
 * | `autocompact`    | `harness::autocompact::models` | no Auto-compact setting, section, row, tick or chip (phase 3, D168) |
 * | `harnesses`      | `harness::harnesses::list`  | no Harness chip, marks or Settings section; every chat is iii's (chat harnesses M2) |
 * | `harnessModels`  | `harness::harnesses::models` | the model picker reads `llm-router` directly (chat harnesses D15) |
 * | `adoptHarnesses` | `<harness>::harness::adopt` | an import is never offered to continue in the agent |
 * | `sessionHarnesses` | `<harness>::harness::sessions` | the import dialog lists no agent's own sessions |
 * | `backgroundHarnesses` | `<harness>::background::list` (and `read`, `stop`, `on-changed`) | no background tray, chips or monitor cards in that harness's chats (chat harnesses H26) |
 * | `optionHarnesses` | `<harness>::harness::options::get` (and `set`, `reset`, `on-changed`) | no mode or option control in that ACP agent's chats |
 * | `sessionPreview` | `acp-client::sessions::preview` | a listed agent's session shows "No preview" |
 * | `regenerateTitle` | `harness::regenerate-title` | no "Regenerate title" |
 * | `agentSignIn`    | `acp-client::sign_in::start` | no Sign in or Sign out on an ACP agent's row in Settings |
 *
 * `claudeAccounts` is phase 4's whole feature (spec §4.3.6, D144): the engine
 * has `harness::retry`, `tmux::accounts::credential` and `session::patch-meta`
 * (a conversation's account is only ever written with a patch, never a
 * `set-meta`). The partial cases read the flags through `claudeAccountsGate`
 * (`lib/backend/claude-accounts.ts`).
 *
 * The control-plane functions are internal (chat-projects D37): only
 * `harness::projects::list`, `harness::set-description` and the two
 * `on-changed` events are in the default list, so the catalogue is read with
 * `include_internal: true`, as the apps' AgentCaps and the mention runtime do.
 *
 * One store for the whole tab: the catalogue is read once, then again (after a
 * short settle) on every `engine::on-functions-changed` and
 * `engine::on-workers-changed`, the console's presence watch. A failed read
 * keeps the last answer. Mock and Storybook backends never read; stories set
 * the answer they want with `setChatCapabilitiesForTests`.
 */
import { useEffect, useSyncExternalStore } from 'react'
import { BACKGROUND_FUNCTION_SUFFIXES } from '@/components/chat/background/background-items'
import { AGENT_OPTIONS_SUFFIXES } from '@/lib/backend/acp-options'
import {
  type RepositorySource,
  repositorySourcesIn,
} from '@/lib/backend/repositories'
import { getIiiClient } from '@/lib/iii-client'

export interface ChatCapabilities {
  /** The catalogue has been read at least once. */
  loaded: boolean
  patchMeta: boolean
  folders: boolean
  projects: boolean
  /** `harness::projects::clone`: a project from a repository's address. */
  cloneProjects: boolean
  /** `harness::projects::create-new`: a project from nothing but a name. */
  createNewProjects: boolean
  /** `shell::repository::clone`: an IDE worker that can do the harness's part of it. */
  cloneRepositories: boolean
  /** `shell::repository::clone-with-account`: with a service's signed-in account. */
  cloneWithAccount: boolean
  /** `shell::repository::create`: the same for a new project. */
  createRepositories: boolean
  /** `shell::worktree::create`: an IDE worker that makes a chat its own checkout. */
  createWorktrees: boolean
  setDescription: boolean
  contextItems: boolean
  /** `harness::link`: pull requests and issues linked to a chat by hand. */
  links: boolean
  chatSettings: boolean
  sideChats: boolean
  /** `harness::retry`: phase 4's harness (the limit card's re-run). */
  harnessRetry: boolean
  /** `tmux::accounts::list`: a tmux worker with Claude Code accounts. */
  tmuxAccounts: boolean
  /** `tmux::accounts::credential`: a tmux worker new enough for the Chat. */
  tmuxCredential: boolean
  /** Accounts in the Chat: `harness::retry`, `tmux::accounts::credential` and `session::patch-meta`. */
  claudeAccounts: boolean
  /**
   * `harness::autocompact::models`: phase 3's harness (D168). Without it,
   * today's screens: no settings page, section, row, tick or chip.
   */
  autocompact: boolean
  /** `harness::harnesses::list`: the harness catalogue (chat harnesses M1). */
  harnesses: boolean
  /** `harness::harnesses::models`: each harness's model list (chat harnesses D15). */
  harnessModels: boolean
  /** `acp-client::sessions::preview`: an acp-client that replays a listed session for the import dialog's preview. */
  sessionPreview: boolean
  /** `acp-client::sign_in::start`: an acp-client that signs its agents in and out from Settings. */
  agentSignIn: boolean
  /** `harness::regenerate-title`: a harness that writes a chat's title again on request. */
  regenerateTitle: boolean
  /** `<harness>::harness::adopt`: the harnesses that can continue a session started outside iii. */
  adoptHarnesses: string[]
  /** `<harness>::harness::sessions`: the harnesses whose agents list their own sessions, for the import dialog. */
  sessionHarnesses: string[]
  /**
   * `<harness>::background::list`, `read`, `stop` and `on-changed`: the
   * harnesses that report a conversation's background shells and monitors
   * (chat harnesses H26). All four, since the tray calls the first three and
   * observes the last. Internal, so only this catalogue (`include_internal`)
   * sees them. A chat shows them only when its harness's row also declares
   * `capabilities.background` (`backgroundHarness`).
   */
  backgroundHarnesses: string[]
  /**
   * `<harness>::harness::options::get`, `set`, `reset` and `on-changed`: the
   * ACP agents whose mode and other options a chat picks. All four, since
   * the composer calls the first three and observes the last.
   */
  optionHarnesses: string[]
  /** `<worker>::repo::view`: the services a repository can be looked up at. */
  repositorySources: RepositorySource[]
}

/** The flags named by one function; `claudeAccounts` is three of them. */
type FunctionCapability = Exclude<
  keyof ChatCapabilities,
  | 'loaded'
  | 'claudeAccounts'
  | 'adoptHarnesses'
  | 'sessionHarnesses'
  | 'backgroundHarnesses'
  | 'optionHarnesses'
  | 'repositorySources'
>

export const CAPABILITY_FUNCTIONS = {
  patchMeta: 'session::patch-meta',
  folders: 'harness::folders::list',
  projects: 'harness::projects::create',
  cloneProjects: 'harness::projects::clone',
  createNewProjects: 'harness::projects::create-new',
  cloneRepositories: 'shell::repository::clone',
  cloneWithAccount: 'shell::repository::clone-with-account',
  createRepositories: 'shell::repository::create',
  createWorktrees: 'shell::worktree::create',
  setDescription: 'harness::set-description',
  contextItems: 'harness::context-items',
  links: 'harness::link',
  chatSettings: 'harness::chat-settings::get',
  sideChats: 'harness::side-chat::open',
  harnessRetry: 'harness::retry',
  tmuxAccounts: 'tmux::accounts::list',
  tmuxCredential: 'tmux::accounts::credential',
  autocompact: 'harness::autocompact::models',
  harnesses: 'harness::harnesses::list',
  harnessModels: 'harness::harnesses::models',
  sessionPreview: 'acp-client::sessions::preview',
  agentSignIn: 'acp-client::sign_in::start',
  regenerateTitle: 'harness::regenerate-title',
} as const satisfies Record<FunctionCapability, string>

export const NO_CHAT_CAPABILITIES: ChatCapabilities = {
  loaded: false,
  patchMeta: false,
  folders: false,
  projects: false,
  cloneProjects: false,
  createNewProjects: false,
  cloneRepositories: false,
  cloneWithAccount: false,
  createRepositories: false,
  createWorktrees: false,
  setDescription: false,
  contextItems: false,
  links: false,
  chatSettings: false,
  sideChats: false,
  harnessRetry: false,
  tmuxAccounts: false,
  tmuxCredential: false,
  claudeAccounts: false,
  autocompact: false,
  harnesses: false,
  harnessModels: false,
  sessionPreview: false,
  agentSignIn: false,
  regenerateTitle: false,
  adoptHarnesses: [],
  sessionHarnesses: [],
  backgroundHarnesses: [],
  optionHarnesses: [],
  repositorySources: [],
}

const ADOPT_SUFFIX = '::harness::adopt'
const SESSIONS_SUFFIX = '::harness::sessions'

/** The harnesses with a function `<harness><suffix>` in the catalogue, sorted. */
function harnessesWith(ids: Set<string>, suffix: string): string[] {
  return [...ids]
    .filter((id) => id.endsWith(suffix))
    .map((id) => id.slice(0, -suffix.length))
    .sort()
}

/**
 * The harnesses with a function for each of `suffixes` in the catalogue,
 * sorted: one missing (an older or partial worker) leaves it out.
 */
function harnessesWithAll(
  ids: Set<string>,
  suffixes: Record<string, string>,
): string[] {
  const [first, ...rest] = Object.values(suffixes)
  return harnessesWith(ids, first).filter((harness) =>
    rest.every((suffix) => ids.has(`${harness}${suffix}`)),
  )
}

const WATCH_FN = 'ade::chat-capabilities-watch'
/** Internal functions included: the control plane is internal (D37). */
export const CATALOG_REQUEST = { include_internal: true } as const
const SETTLE_MS = 300

let current: ChatCapabilities = NO_CHAT_CAPABILITIES
let started = false
let frozen = false
let settleTimer: ReturnType<typeof setTimeout> | null = null
let readSeq = 0
const listeners = new Set<() => void>()

function emit(): void {
  for (const listener of listeners) listener()
}

function same(a: ChatCapabilities, b: ChatCapabilities): boolean {
  return (Object.keys(a) as (keyof ChatCapabilities)[]).every((key) => {
    const [x, y] = [a[key], b[key]]
    // A fresh catalogue read builds a new list: compare its ids, not the array.
    if (Array.isArray(x) && Array.isArray(y))
      return JSON.stringify(x) === JSON.stringify(y)
    return x === y
  })
}

function set(next: ChatCapabilities): void {
  if (same(current, next)) return
  current = next
  emit()
}

/** The capabilities in an `engine::functions::list` answer. */
export function capabilitiesFromCatalog(response: unknown): ChatCapabilities {
  const rows = (response as { functions?: unknown } | null)?.functions
  const ids = new Set<string>()
  if (Array.isArray(rows)) {
    for (const row of rows) {
      const id = (row as { function_id?: unknown } | null)?.function_id
      if (typeof id === 'string') ids.add(id)
    }
  }
  return {
    loaded: true,
    patchMeta: ids.has(CAPABILITY_FUNCTIONS.patchMeta),
    folders: ids.has(CAPABILITY_FUNCTIONS.folders),
    projects: ids.has(CAPABILITY_FUNCTIONS.projects),
    cloneProjects: ids.has(CAPABILITY_FUNCTIONS.cloneProjects),
    createNewProjects: ids.has(CAPABILITY_FUNCTIONS.createNewProjects),
    cloneRepositories: ids.has(CAPABILITY_FUNCTIONS.cloneRepositories),
    cloneWithAccount: ids.has(CAPABILITY_FUNCTIONS.cloneWithAccount),
    createRepositories: ids.has(CAPABILITY_FUNCTIONS.createRepositories),
    createWorktrees: ids.has(CAPABILITY_FUNCTIONS.createWorktrees),
    setDescription: ids.has(CAPABILITY_FUNCTIONS.setDescription),
    contextItems: ids.has(CAPABILITY_FUNCTIONS.contextItems),
    links: ids.has(CAPABILITY_FUNCTIONS.links),
    chatSettings: ids.has(CAPABILITY_FUNCTIONS.chatSettings),
    sideChats: ids.has(CAPABILITY_FUNCTIONS.sideChats),
    harnessRetry: ids.has(CAPABILITY_FUNCTIONS.harnessRetry),
    tmuxAccounts: ids.has(CAPABILITY_FUNCTIONS.tmuxAccounts),
    tmuxCredential: ids.has(CAPABILITY_FUNCTIONS.tmuxCredential),
    claudeAccounts:
      ids.has(CAPABILITY_FUNCTIONS.harnessRetry) &&
      ids.has(CAPABILITY_FUNCTIONS.tmuxCredential) &&
      ids.has(CAPABILITY_FUNCTIONS.patchMeta),
    autocompact: ids.has(CAPABILITY_FUNCTIONS.autocompact),
    harnesses: ids.has(CAPABILITY_FUNCTIONS.harnesses),
    harnessModels: ids.has(CAPABILITY_FUNCTIONS.harnessModels),
    sessionPreview: ids.has(CAPABILITY_FUNCTIONS.sessionPreview),
    agentSignIn: ids.has(CAPABILITY_FUNCTIONS.agentSignIn),
    regenerateTitle: ids.has(CAPABILITY_FUNCTIONS.regenerateTitle),
    adoptHarnesses: harnessesWith(ids, ADOPT_SUFFIX),
    sessionHarnesses: harnessesWith(ids, SESSIONS_SUFFIX),
    backgroundHarnesses: harnessesWithAll(ids, BACKGROUND_FUNCTION_SUFFIXES),
    optionHarnesses: harnessesWithAll(ids, AGENT_OPTIONS_SUFFIXES),
    repositorySources: repositorySourcesIn(ids),
  }
}

/** Read the catalogue now; a newer read wins and a failed one keeps the last answer. */
export async function refreshChatCapabilities(): Promise<ChatCapabilities> {
  if (frozen) return current
  const seq = ++readSeq
  try {
    const client = await getIiiClient()
    const response = await client.call(
      'engine::functions::list',
      CATALOG_REQUEST,
    )
    if (seq === readSeq && !frozen) set(capabilitiesFromCatalog(response))
  } catch {
    // keep the last known answer
  }
  return current
}

function scheduleRefresh(): void {
  if (settleTimer) clearTimeout(settleTimer)
  settleTimer = setTimeout(() => {
    settleTimer = null
    void refreshChatCapabilities()
  }, SETTLE_MS)
}

/**
 * Start watching the engine (real backend only). Idempotent: the first call
 * reads the catalogue and creates the two observers for the life of the tab.
 */
export function startChatCapabilities(): void {
  if (started || frozen) return
  started = true
  void refreshChatCapabilities()
  void (async () => {
    try {
      const client = await getIiiClient()
      const localFnId = `${WATCH_FN}::${Math.random().toString(36).slice(2, 10)}`
      client.on(localFnId, () => scheduleRefresh())
      const target = `${localFnId}::${client.browserId}`
      client.observe('engine::on-functions-changed', target)
      client.observe('engine::on-workers-changed', target)
    } catch {
      // No engine yet: the next start (a reconnect remounts) tries again.
      started = false
    }
  })()
}

export function getChatCapabilities(): ChatCapabilities {
  return current
}

export function subscribeChatCapabilities(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/**
 * The live capabilities. `enabled` is false on mock and Storybook backends:
 * nothing is read and the answer stays whatever was set (none by default).
 */
export function useChatCapabilities(enabled = true): ChatCapabilities {
  useEffect(() => {
    if (enabled) startChatCapabilities()
  }, [enabled])
  return useSyncExternalStore(
    subscribeChatCapabilities,
    getChatCapabilities,
    getChatCapabilities,
  )
}

/**
 * The capabilities as last read, without starting a read: for a surface that
 * only follows what the chat already asked for (the Sections menu).
 */
export function useKnownChatCapabilities(): ChatCapabilities {
  return useSyncExternalStore(
    subscribeChatCapabilities,
    getChatCapabilities,
    getChatCapabilities,
  )
}

/** Tests and stories: pin an answer (no engine reads until reset). */
export function setChatCapabilitiesForTests(
  next: Partial<ChatCapabilities> | null,
): void {
  if (next === null) {
    frozen = false
    started = false
    readSeq++
    current = NO_CHAT_CAPABILITIES
    emit()
    return
  }
  frozen = true
  const merged = { ...NO_CHAT_CAPABILITIES, loaded: true, ...next }
  // `claudeAccounts` follows its three functions unless a test pins it.
  if (next.claudeAccounts === undefined) {
    merged.claudeAccounts =
      merged.harnessRetry && merged.tmuxCredential && merged.patchMeta
  }
  set(merged)
}
