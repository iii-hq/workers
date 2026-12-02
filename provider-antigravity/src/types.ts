/** Router `ErrorKind`: only `rate_limited` and `transient` are retried by llm-router. */
export type ErrorKind = 'auth_expired' | 'rate_limited' | 'context_overflow' | 'transient' | 'permanent'

/** Router `Usage` (all optional; the router fills `cost_usd` from pricing). */
export type Usage = {
  input?: number
  output?: number
  cache_read?: number
  reasoning?: number
}

/** Router `AgentFunction`: a function the caller offers the model this turn. */
export type AgentFunction = { name: string; description?: string; parameters?: unknown }

/** One pickable model. `efforts` are the reasoning efforts it can run at, in UI order. */
export type AgentModel = { id: string; label: string; efforts?: string[]; vision?: boolean; contextWindow?: number }

/** ACP prompt content, the subset this client sends. */
export type PromptBlock = { type: 'text'; text: string } | { type: 'image'; mimeType: string; data: string }

export type TurnOptions = {
  /** Upstream model id, or `default` to keep agy's own configured model. */
  model: string
  /** The caller's `thinking_level`, mapped onto one of the model's efforts. */
  effort?: string
  systemPrompt?: string
  /** The conversation, flattened into one user message, then its images. */
  prompt: PromptBlock[]
  /** Functions the caller offers; the agent sees them as tools of an MCP server. */
  tools: AgentFunction[]
  signal: AbortSignal
  onText: (delta: string) => void
  onThinking: (delta: string) => void
  /** A complete call to one of `tools`; the turn ends after the model's calls. */
  onCall: (name: string, args: Record<string, unknown>) => void
  /** The agent tried one of its own tools, which are blocked. */
  onToolAttempt: (name: string) => void
}

export type TurnResult =
  | { ok: true; usage?: Usage; truncated?: boolean }
  | { ok: false; aborted: true }
  | { ok: false; aborted?: false; message: string; kind: ErrorKind }

/** What the setup screen shows about agy. Presence flags only, never secrets. */
export type AgentProbe = {
  binary: { path: string; source: 'setting' | 'env' | 'home' | 'path'; version: string | null; error: string | null }
  /**
   * How agy may be signed in, as the Antigravity docs describe it. Hints only: the keyring is not
   * looked at, and `signed_in` in the status comes from what agy actually did.
   */
  credentials: {
    /** ~/.gemini/antigravity-cli/antigravity-oauth-token exists (never read). */
    token_file: boolean
    /** settings.json has `"modelProvider": "gemini"` and GEMINI_API_KEY is set for the worker. */
    api_key: boolean
    /** AGY_ADC_AUTH=true: Application Default Credentials. */
    adc: boolean
  }
  /** The interactive sign-in the user runs in a terminal. */
  login: { command: string; cwd: string }
}

/**
 * The Antigravity boundary: what provider.ts (llm-router plumbing) needs from antigravity.ts (agy
 * specifics). createAntigravity builds it; the tests build it around a fake agy.
 */
export type Antigravity = {
  providerId: string
  displayName: string
  iconSvg: string
  /** The model a new agy session starts on, which the catalog offers as `default`. */
  defaultModel: Pick<AgentModel, 'vision' | 'contextWindow'>
  /** Tokens agy adds to every prompt (its own system prompt and tool schemas). */
  promptOverheadTokens: number
  /** Rejects with an Error that may carry the router `kind` of the failure. */
  listModels: () => Promise<AgentModel[]>
  run: (options: TurnOptions) => Promise<TurnResult>
  /** Cheap setup check: no model listing, no prompt. */
  probe: () => Promise<AgentProbe>
}
