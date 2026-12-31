/** What goes round in the playground's harness: the words of iii's harness, in TypeScript. */

/** The workers a turn goes through; each is a figure on the page. */
export type WorkerId = 'harness' | 'session' | 'context' | 'router' | 'docs' | 'app'

/** A function the model may call, by its iii id (`app::write`). */
export interface FunctionSpec {
  id: string
  description: string
  /** JSON Schema of its input. */
  input: { type: 'object'; properties: Record<string, unknown>; required: string[]; additionalProperties: false }
}

export interface Call {
  /** The provider's id of the call: its result goes back under it. */
  id: string
  fn: string
  input: unknown
}

export interface Result {
  id: string
  fn: string
  text: string
  failed: boolean
}

/** A session's transcript, append-only. */
export type Entry =
  | {
      role: 'user'
      id: string
      text: string
      /** What the page adds for the model alone: the app was put back to an earlier version, say. */
      note?: string
    }
  | {
      role: 'assistant'
      id: string
      text: string
      thinking: string
      calls: Call[]
      /** What the provider sent, as it sent it: it goes back unchanged. */
      raw: unknown
      stop: Stop
    }
  | { role: 'function'; id: string; results: Result[] }

/** Why a reply ended. Calls run only after `calls`: any other end can leave one cut off. */
export type Stop = 'end' | 'calls' | 'length' | 'refusal'

export interface Usage {
  /** Tokens read, those of the cache included. */
  input: number
  cached: number
  output: number
}

export interface ChatRequest {
  model: string
  effort: Effort
  system: string
  functions: FunctionSpec[]
  entries: Entry[]
}
export type Effort = 'low' | 'medium' | 'high'

/** What arrives while a reply is being written. */
export type Delta =
  | { kind: 'text'; text: string }
  | { kind: 'thinking'; text: string }
  /** A piece of a call's input, as JSON text. */
  | { kind: 'call'; index: number; fn?: string; json: string }

export interface Reply {
  text: string
  thinking: string
  calls: Call[]
  raw: unknown
  stop: Stop
  usage: Usage
}

/** What the model reads of what a person sent. */
export const readOf = (e: { text: string; note?: string }): string => (e.note ? `${e.text}\n\n${e.note}` : e.text)

export type ProviderId = 'anthropic' | 'openai' | 'deepseek' | 'script'

export interface Provider {
  id: ProviderId
  title: string
  /** The models the key can use, best first; it is also how a key is tried. */
  models(signal?: AbortSignal): Promise<string[]>
  chat(request: ChatRequest, on: (delta: Delta) => void, signal: AbortSignal): Promise<Reply>
}

/** Something a provider answered instead of a reply. */
export class ProviderError extends Error {
  readonly kind: 'key' | 'credit' | 'busy' | 'network' | 'input' | 'other'
  /** How long it asked to be left alone, ms. */
  readonly retryAfter: number | null
  constructor(kind: ProviderError['kind'], message: string, retryAfter: number | null = null) {
    super(message)
    this.name = 'ProviderError'
    this.kind = kind
    this.retryAfter = retryAfter
  }
}
