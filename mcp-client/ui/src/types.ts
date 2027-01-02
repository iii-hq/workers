/**
 * The mcp-client worker's wire shapes, field for field as serde emits them
 * (snake_case; a Rust `Option<T>` is `T | null`; timestamps are unix ms).
 */

export type ServerState =
  | 'disabled'
  | 'config_error'
  | 'unapproved'
  | 'connecting'
  | 'ready'
  | 'unavailable'
  | 'auth_failed'
  | 'needs_login'
export type Stage = 'config' | 'approval' | 'secret' | 'connect' | 'authorize' | 'tools'
export type ErrorCode =
  | 'invalid_config'
  | 'stdio_disabled'
  | 'unapproved'
  | 'secret_missing'
  | 'secret_not_shared'
  | 'spawn_failed'
  | 'exited'
  | 'connect_failed'
  | 'handshake_failed'
  | 'credential_rejected'
  | 'login_required'
  | 'rate_limited'
  | 'list_failed'
export type AuthKind = 'none' | 'bearer' | 'header' | 'client_credentials' | 'oauth'

/** The MCP tool annotations the server sent, as it sent them. */
export interface ToolAnnotations {
  readOnlyHint?: boolean
  destructiveHint?: boolean
  idempotentHint?: boolean
  openWorldHint?: boolean
  title?: string
}

export interface ToolRow {
  name: string
  function_id: string
  registered: boolean
  annotations: ToolAnnotations | null
}

export interface ResourceFn {
  name: 'list' | 'read' | 'templates'
  function_id: string
  registered: boolean
}

export interface PromptRow {
  name: string
  function_id: string
  registered: boolean
  title: string | null
  arguments: number
  required: number
}

export interface Skipped {
  kind: 'tool' | 'prompt'
  name: string
  reason: string
}

export interface ProcessInfo {
  pid: number | null
  started_at: number | null
  restarts: number
  restart_budget: number
  next_restart_at: number | null
  last_exit: { code: number | null; signal: number | null } | null
}

export interface LoginInfo {
  pending: boolean
  expires_at: number
}

export interface Server {
  manual?: boolean
  name: string
  transport: 'http' | 'stdio'
  target: string
  auth: AuthKind
  state: ServerState
  stage: Stage | null
  since: number
  error: { code: ErrorCode; message: string } | null
  approved: boolean
  fingerprint: string
  protocol_version: string | null
  server_info: { name: string; title: string | null; version: string } | null
  tools_listed: boolean
  tools: ToolRow[]
  skipped: Skipped[]
  has_instructions: boolean
  capabilities: { resources: boolean; prompts: boolean }
  resource_functions: ResourceFn[]
  prompts: PromptRow[]
  list_errors: { prompts: string | null; templates: string | null }
  login: LoginInfo | null
  process: ProcessInfo | null
}

export interface ServersList {
  stdio_enabled: boolean
  callback_url: string
  servers: Server[]
}

export interface Issue {
  /** JSON pointer into the candidate value. */
  path: string
  message: string
}

export interface Effects {
  runs: string | null
  sends: { ref: string; host: string }[]
}

export interface ServerValidation {
  ok: boolean
  errors: Issue[]
  warnings: Issue[]
  fingerprint: string
  effects: Effects
}

export interface ValidateResponse {
  servers: Record<string, ServerValidation>
}

export interface ProcessLogs {
  lines: { ts: number; text: string }[]
  dropped: number
}

export interface FormField {
  name: string
  label: string
  description: string | null
  required: boolean
  kind: 'string' | 'number' | 'integer' | 'boolean' | 'choice' | 'choices'
  options: { value: string; label: string }[]
  format: string | null
  min: number | null
  max: number | null
}

export interface FormPart {
  key: string
  message: string
  fields: FormField[]
}

/** One row of `forms::list`: a tool call that waits for a person. */
export interface OpenForm {
  id: string
  server: string
  tool: string
  asked_at: number
  expires_at: number
  parts: FormPart[]
}

export type FormAction = 'accept' | 'decline' | 'cancel'

export interface FormAnswered {
  outcome: 'done' | 'failed' | 'asked_again' | 'unknown' | 'not_sent'
  message: string | null
  result: unknown
}

export interface LoginStart {
  authorize_url: string
  redirect_uri: string
  expires_at: number
}

/** One row of `mcp::<server>::resources::list`; an optional field the server did not send is absent. */
export interface Resource {
  uri: string
  name: string
  title?: string
  description?: string
  mime_type?: string
  size?: number
}

/** One page of `resources::list`; `next_cursor` only while the server holds more. */
export interface ResourcePage {
  resources: Resource[]
  next_cursor?: string
  truncated?: boolean
}

/** One row of `mcp::<server>::resources::templates`. */
export interface ResourceTemplate {
  uri_template: string
  name: string
  title?: string
  description?: string
  mime_type?: string
}

/** One row of `engine::functions::list`. */
export interface EngineFunction {
  function_id: string
  description?: string
  metadata?: Record<string, unknown>
}

/** The reply of `engine::functions::info`. */
export interface FunctionInfo {
  function_id: string
  description?: string
  request_schema?: unknown
  response_schema?: unknown
  metadata?: Record<string, unknown>
}

/** What column 2 has selected: a pinned row or one function. */
export type Item =
  | { kind: 'connection' }
  | { kind: 'process' }
  | { kind: 'access' }
  | { kind: 'forms' }
  | { kind: 'function'; functionId: string }

/** The page's place: the server of column 1 and the item of column 2. */
export interface Selection {
  server: string | null
  item: Item | null
}
