import { randomUUID } from 'node:crypto'
import { hostname } from 'node:os'
import type { IIIClient } from 'iii-sdk'
import { DEFAULT_MODEL } from './antigravity.ts'
import type { AgentFunction, AgentModel, Antigravity, ErrorKind, PromptBlock, Usage } from './types.ts'

const PING_INTERVAL_MS = 25_000
const CALL_TIMEOUT_MS = 15_000
const SHUTDOWN_SETTLE_MS = 5_000
// Used when agy's window for a model is not known. Output limits are not reported at all.
const CONTEXT_WINDOW = 200_000
const MAX_OUTPUT_TOKENS = 64_000
const WORKER_ID = 'provider-antigravity'

type JsonObject = Record<string, unknown>
type StopReason = 'end' | 'length' | 'aborted' | 'function_call'
/** The result of a model listing or a turn, as the settings screen reports it. */
type Outcome = { ok: boolean; at: number; message?: string; kind?: ErrorKind }

export type ProviderWriter = {
  sendMessage: (message: string) => void
  close: () => void
  stream?: { on: (event: string, listener: () => void) => void }
}

type StreamInput = {
  writer: ProviderWriter
  model: string
  systemPrompt?: string
  messages: JsonObject[]
  tools: AgentFunction[]
  thinkingLevel?: string
  resolutionKey?: string
}

/** Registers Antigravity (`agy acp`) as the llm-router provider `antigravity` and streams its turns as router frames. */
export class AntigravityProvider {
  readonly iii: IIIClient
  readonly agent: Antigravity
  private models: AgentModel[] = []
  private token: string | null = null
  private persistedToken: string | null = null
  private tokenLoaded = false
  private closed = false
  private rebind: Promise<void> | null = null
  private rebindRequested = false
  // What the settings screen reports; kept in memory only.
  private listing: Outcome | null = null
  private registered = false
  private lastTurnError: Outcome | null = null
  private readonly inflight = new Map<string, Set<AbortController>>()
  private readonly controllers = new Set<AbortController>()
  private readonly activeStreams = new Set<Promise<unknown>>()

  constructor(iii: IIIClient, agent: Antigravity) {
    this.iii = iii
    this.agent = agent
  }

  get providerId(): string {
    return this.agent.providerId
  }

  register(): void {
    const id = this.providerId
    const anyObject = { type: 'object', additionalProperties: true } as const
    this.iii.registerFunction(`provider::${id}::stream`, (payload: unknown) => this.trackStream(payload), {
      description: `Stream a ${this.agent.displayName} turn through the local agy over ACP.`,
      request_format: anyObject,
      response_format: { type: 'object', properties: { ok: { type: 'boolean' } } },
      metadata: { internal: true },
    })
    this.iii.registerFunction(
      `provider::${id}::abort`,
      async (payload: unknown) => ({ aborted: this.abort(String(record(payload)?.request_id ?? '')) }),
      {
        description: `Cancel an in-flight ${this.agent.displayName} turn.`,
        request_format: { type: 'object', properties: { request_id: { type: 'string' } } },
        response_format: { type: 'object', properties: { aborted: { type: 'boolean' } } },
        metadata: { internal: true },
      },
    )
    // The router also finds live providers by this exact id and calls it directly.
    this.iii.registerFunction(
      `provider::${id}::on_router_ready`,
      async () => {
        void this.rebindAndDeclare()
        return { ok: true }
      },
      {
        description: `Re-register ${this.agent.displayName} after an llm-router restart.`,
        request_format: anyObject,
        response_format: { type: 'object', properties: { ok: { type: 'boolean' } } },
        metadata: { internal: true },
      },
    )
    this.iii.observe({ function_id: 'router::on-ready', capture: ['output'] }, `provider::${id}::on_router_ready`)
    // Read by the settings screen; returns presence flags, never a token or key.
    this.iii.registerFunction(`provider::${id}::status`, () => this.status(), {
      description: `${this.agent.displayName}: host, binary, version, sign-in state, model count and last error.`,
      request_format: { type: 'object', properties: {} },
      response_format: anyObject,
    })
    this.iii.registerFunction(
      `provider::${id}::refresh_models`,
      async () => {
        await this.refresh()
        return { count: this.models.length + 1 }
      },
      {
        description: `Re-list ${this.agent.displayName} models and re-declare them to llm-router.`,
        request_format: { type: 'object', properties: {} },
        response_format: { type: 'object', properties: { count: { type: 'number' } } },
      },
    )
    void this.rebindAndDeclare()
  }

  /** Re-lists models with the current binary and re-registers; shares the rebind loop, so it never races it. */
  refresh(): Promise<void> {
    return this.rebindAndDeclare()
  }

  async status(): Promise<JsonObject> {
    const probe = await this.agent.probe()
    const listing = this.listing
    return {
      // The machine agy must be installed and signed in on; the ADE may be open elsewhere.
      host: hostname(),
      binary: probe.binary,
      signed_in: probe.binary.error ? null : signedIn(listing, this.lastTurnError),
      credentials: probe.credentials,
      models: {
        count: this.models.length + 1, // + the default model
        listed_at: listing?.at ?? null,
        error: listing?.ok === false ? listing.message : null,
        error_kind: listing?.ok === false ? (listing.kind ?? null) : null,
      },
      registered: this.registered,
      last_turn_error: this.lastTurnError && {
        kind: this.lastTurnError.kind,
        message: this.lastTurnError.message,
        at: this.lastTurnError.at,
      },
      login: probe.login,
    }
  }

  async close(): Promise<void> {
    this.closed = true
    for (const controller of this.controllers) controller.abort()
    await settleWithin([...this.activeStreams], SHUTDOWN_SETTLE_MS)
  }

  /** Router declaration with a static catalog: the router stores `models` on every register. */
  declaration(models: AgentModel[]): JsonObject {
    const id = this.providerId
    return {
      id,
      display_name: this.agent.displayName,
      worker_id: WORKER_ID,
      // agy owns its login; there is no key for the router to hold.
      credential_optional: true,
      supports_model_listing: false,
      icon_svg: this.agent.iconSvg,
      defaults: { max_tokens: MAX_OUTPUT_TOKENS },
      default_models: [`${id}/${DEFAULT_MODEL}`],
      models: catalogModels(this.agent, models),
    }
  }

  async declareOnce(): Promise<void> {
    try {
      this.models = await this.agent.listModels()
      this.listing = { ok: true, at: Date.now() }
    } catch (error) {
      const kind = record(error)?.kind
      this.listing = {
        ok: false,
        at: Date.now(),
        message: errorText(error),
        kind: typeof kind === 'string' ? (kind as ErrorKind) : undefined,
      }
      console.warn(
        `${this.providerId}: model listing failed, keeping ${this.models.length} known models: ${errorText(error)}`,
      )
    }
    const payload = this.declaration(this.models)
    const token = await this.loadToken()
    if (token) payload.token = token
    const response = record(
      await this.iii.call({ function_id: 'router::provider::register', payload, timeoutMs: CALL_TIMEOUT_MS }),
    )
    const issued = response?.registration_token
    if (typeof issued !== 'string' || !issued)
      throw new Error('router::provider::register returned no registration_token')
    // The router is bound to `issued` now: keep it before persisting, or a failed write locks the id out.
    this.token = issued
    if (issued !== this.persistedToken) {
      await this.iii.call({
        function_id: 'state::set',
        payload: { scope: this.tokenScope(), key: 'registration_token', value: issued },
        timeoutMs: CALL_TIMEOUT_MS,
      })
      this.persistedToken = issued
    }
    this.registered = true
    console.log(`${this.providerId}: registered with llm-router (${this.models.length + 1} models)`)
  }

  private tokenScope(): string {
    return `provider-${this.providerId}`
  }

  private async loadToken(): Promise<string | null> {
    if (this.tokenLoaded) return this.token
    const value = await this.iii.call({
      function_id: 'state::get',
      payload: { scope: this.tokenScope(), key: 'registration_token' },
      timeoutMs: CALL_TIMEOUT_MS,
    })
    this.token = typeof value === 'string' && value ? value : null
    this.persistedToken = this.token
    this.tokenLoaded = true
    return this.token
  }

  private rebindAndDeclare(): Promise<void> {
    this.rebindRequested = true
    if (this.rebind) return this.rebind
    const run = async () => {
      while (this.rebindRequested && !this.closed) {
        this.rebindRequested = false
        let delay = 500
        while (!this.closed) {
          try {
            await this.declareOnce()
            break
          } catch (error) {
            this.registered = false
            console.warn(`${this.providerId}: registration failed, retrying in ${delay}ms: ${errorText(error)}`)
          }
          await new Promise((resolve) => setTimeout(resolve, delay))
          delay = Math.min(delay * 2, 10_000)
        }
      }
    }
    this.rebind = run().finally(() => {
      this.rebind = null
    })
    return this.rebind
  }

  private trackStream(payload: unknown): Promise<{ ok: true }> {
    const stream = this.stream(payload)
    const tracked = stream.finally(() => this.activeStreams.delete(tracked))
    this.activeStreams.add(tracked)
    return tracked
  }

  private async stream(payload: unknown): Promise<{ ok: true }> {
    const body = record(payload)
    // Without a writer there is no channel to report on; throwing lets the router fail the attempt.
    const writer = providerWriter(body?.writer_ref)
    const input = parseStreamInput(body ?? {}, writer)
    const frames = new Frames(writer, input?.model ?? String(body?.model ?? ''), this.providerId)
    const controller = new AbortController()
    let settled = false
    const onChannelGone = () => {
      if (!settled) controller.abort()
    }
    // Listen before the first write: an 'error' with no listener would crash the worker.
    writer.stream?.on('close', onChannelGone)
    writer.stream?.on('error', onChannelGone)
    // The SDK opens the channel on the first message: send one before anything slow.
    frames.ping()
    if (!input) {
      frames.error('provider stream input needs a model and a messages array', 'permanent')
      writer.close()
      return { ok: true }
    }

    this.controllers.add(controller)
    const key = input.resolutionKey
    if (key) {
      const set = this.inflight.get(key) ?? new Set<AbortController>()
      set.add(controller)
      this.inflight.set(key, set)
    }
    const ping = setInterval(() => frames.ping(), PING_INTERVAL_MS)
    ping.unref()
    const toolAttempts = new Set<string>()
    let calls = 0

    try {
      if (this.closed) {
        frames.error(`${this.providerId} provider is shutting down`, 'transient')
        return { ok: true }
      }
      const result = await this.agent.run({
        model: upstreamModel(input.model, this.providerId),
        effort: input.thinkingLevel,
        systemPrompt: [hostInstructions(input.tools.length > 0), input.systemPrompt?.trim()]
          .filter(Boolean)
          .join('\n\n'),
        prompt: renderPrompt(input.messages),
        tools: input.tools,
        signal: controller.signal,
        onText: (delta) => frames.text(delta),
        onThinking: (delta) => frames.thinking(delta),
        onCall: (name, args) => {
          calls += 1
          frames.functionCall(`call_${randomUUID()}`, name, args)
        },
        onToolAttempt: (name) => {
          toolAttempts.add(name)
          // The blocked attempt ends an agent step: the next step's text is a new block.
          frames.endBlock()
        },
      })
      if (toolAttempts.size > 0) {
        frames.warn(`${this.agent.displayName} built-in tools were blocked: ${[...toolAttempts].join(', ')}`)
      }
      if (result.ok) {
        this.lastTurnError = null
        frames.finish(calls > 0 ? 'function_call' : result.truncated ? 'length' : 'end', result.usage)
      }
      // A shutdown is not the user's cancel: report it as retryable, not as an aborted turn.
      else if (result.aborted && this.closed) frames.error(`${this.providerId} provider is shutting down`, 'transient')
      else if (result.aborted) frames.finish('aborted')
      else {
        this.lastTurnError = { ok: false, at: Date.now(), message: result.message, kind: result.kind }
        frames.error(result.message, result.kind)
      }
    } catch (error) {
      this.lastTurnError = { ok: false, at: Date.now(), message: errorText(error), kind: 'transient' }
      frames.error(errorText(error), 'transient')
    } finally {
      settled = true
      clearInterval(ping)
      this.controllers.delete(controller)
      if (key) {
        const set = this.inflight.get(key)
        set?.delete(controller)
        if (set?.size === 0) this.inflight.delete(key)
      }
      writer.close()
    }
    return { ok: true }
  }

  /** Router abort: `request_id` is the `resolution_key` it sent on every stream attempt. */
  abort(requestId: string): boolean {
    const set = this.inflight.get(requestId)
    if (!set) return false
    let aborted = false
    for (const controller of set) {
      if (!controller.signal.aborted) {
        controller.abort()
        aborted = true
      }
    }
    return aborted
  }
}

/** Writes router `AssistantMessageEvent` frames: thinking and text blocks, then any function calls. */
export class Frames {
  private readonly writer: ProviderWriter
  private readonly model: string
  private readonly provider: string
  private readonly warnings: string[] = []
  private readonly content: JsonObject[] = []
  private open: { type: 'text' | 'thinking'; text: string } | null = null
  private started = false
  private terminal = false
  private transportFailed = false

  constructor(writer: ProviderWriter, model: string, provider: string) {
    this.writer = writer
    this.model = model
    this.provider = provider
  }

  ping(): void {
    if (!this.terminal) this.send({ type: 'ping' })
  }

  warn(warning: string): void {
    this.warnings.push(warning)
  }

  text(delta: string): void {
    this.block('text', delta)
  }

  thinking(delta: string): void {
    this.block('thinking', delta)
  }

  endBlock(): void {
    if (!this.terminal) this.closeBlock()
  }

  /** One complete call: the arguments are known up front, so they go out as a single delta. */
  functionCall(id: string, functionId: string, args: JsonObject): void {
    if (this.terminal) return
    this.start()
    this.closeBlock()
    const block = { type: 'function_call', id, function_id: functionId, arguments: {} as JsonObject }
    this.content.push(block)
    this.send({ type: 'functioncall_start', partial: this.message('function_call') })
    this.send({ type: 'functioncall_delta', id, delta: JSON.stringify(args) })
    block.arguments = args
    this.send({ type: 'functioncall_end', partial: this.message('function_call') })
  }

  finish(stopReason: StopReason, usage?: Usage): void {
    if (this.terminal) return
    this.start()
    this.closeBlock()
    const message = this.message(stopReason)
    if (usage && Object.keys(usage).length > 0) {
      message.usage = usage
      this.send({ type: 'usage', usage })
    }
    this.send({ type: 'stop', stop_reason: stopReason })
    this.send({ type: 'done', message })
    this.terminal = true
  }

  /** An error before `start` stays retryable by the router; after it, it is final. */
  error(errorMessage: string, kind: ErrorKind): void {
    if (this.terminal) return
    this.closeBlock()
    const error = this.message('error')
    error.error_message = errorMessage
    error.error_kind = kind
    this.send({ type: 'error', error })
    this.terminal = true
  }

  private block(type: 'text' | 'thinking', delta: string): void {
    if (!delta || this.terminal) return
    this.start()
    if (this.open?.type !== type) {
      this.closeBlock()
      this.open = { type, text: '' }
      this.content.push(this.open)
      this.send({ type: `${type}_start`, partial: this.message('end') })
    }
    ;(this.open as { text: string }).text += delta
    this.send({ type: `${type}_delta`, delta })
  }

  private start(): void {
    if (this.started) return
    this.started = true
    this.send({ type: 'start', partial: this.message('end') })
  }

  private closeBlock(): void {
    if (!this.open) return
    const { type } = this.open
    this.open = null
    this.send({ type: `${type}_end`, partial: this.message('end') })
  }

  private message(stopReason: string): JsonObject {
    return {
      role: 'assistant',
      content: this.content.map((block) => ({ ...block })),
      stop_reason: stopReason,
      ...(this.warnings.length > 0 ? { warnings: [...this.warnings] } : {}),
      model: this.model,
      provider: this.provider,
      timestamp: Date.now(),
    }
  }

  private send(frame: JsonObject): void {
    if (this.transportFailed) return
    try {
      this.writer.sendMessage(JSON.stringify(frame))
    } catch {
      this.transportFailed = true
    }
  }
}

function catalogModels(agent: Antigravity, models: AgentModel[]): JsonObject[] {
  const { providerId, displayName } = agent
  const entry = (id: string, label: string, model: Pick<AgentModel, 'vision' | 'contextWindow' | 'efforts'>) => {
    const contextWindow = model.contextWindow ?? CONTEXT_WINDOW
    const efforts = model.efforts ?? []
    return {
      id: `${providerId}/${id}`,
      provider: providerId,
      display_name: label,
      context_window: contextWindow,
      max_output_tokens: MAX_OUTPUT_TOKENS,
      // The agent's own prompt rides along on every call, unseen by the caller's token budget.
      input_limit: Math.max(0, contextWindow - MAX_OUTPUT_TOKENS - agent.promptOverheadTokens),
      supports_tools: true, // native: the functions are tools of a stub MCP server
      supports_vision: model.vision === true, // images go to the agent as ACP image blocks
      supports_cache: false,
      supports_structured_output: false,
      // The console's effort picker reads these; the chosen thinking_level picks the agent's variant.
      supports_thinking: efforts.length > 0,
      ...(efforts.length > 0
        ? {
            supports_thinking_off: false,
            supports_xhigh: efforts.includes('xhigh'),
            reasoning_efforts: efforts.map((effort) => ({ effort })),
          }
        : {}),
    }
  }
  return [
    entry(DEFAULT_MODEL, `${displayName}: default model`, agent.defaultModel),
    ...models.filter((model) => model.id !== DEFAULT_MODEL).map((model) => entry(model.id, model.label, model)),
  ]
}

/**
 * Sign-in state without asking the agent: a model listing that worked means signed in, an auth
 * failure of the listing or of a newer turn means signed out, anything else is unknown.
 */
export function signedIn(listing: Outcome | null, lastTurnError: Outcome | null): boolean | null {
  if (lastTurnError?.kind === 'auth_expired' && lastTurnError.at >= (listing?.at ?? 0)) return false
  if (listing?.ok) return true
  return listing?.kind === 'auth_expired' ? false : null
}

export function upstreamModel(model: string, providerId: string): string {
  const prefix = `${providerId}/`
  const bare = model.startsWith(prefix) ? model.slice(prefix.length) : model
  return bare || DEFAULT_MODEL
}

/** Goes ahead of the caller's system prompt: the agent's own persona does not know it is behind an API. */
export function hostInstructions(hasTools: boolean): string {
  return [
    'You are the model behind an API. The user message holds a conversation: reply to its last turn, in the language the user writes in.',
    'Your own tools (commands, files, browser, web) are blocked.',
    hasTools
      ? 'Act only through the tools of the `iii` MCP server. The host runs each call and returns its result in the next turn; never invent a result.'
      : 'You have no tools: answer with text.',
  ].join(' ')
}

type ImageBlock = Extract<PromptBlock, { type: 'image' }>

/**
 * The agent takes one user message per session, so the whole history is flattened into it. Images
 * keep a `[image N]` marker in the text and follow it as image blocks, each after its marker.
 */
export function renderPrompt(messages: JsonObject[]): PromptBlock[] {
  const images: ImageBlock[] = []
  const turns = messages
    .map((message) => {
      const role = String(message.role ?? 'user')
      const text = renderContent(message, images)
      return text ? `[${role}]\n${text}` : ''
    })
    .filter(Boolean)
  return [
    { type: 'text', text: `<conversation>\n${turns.join('\n\n')}\n</conversation>` },
    ...images.flatMap((image, index): PromptBlock[] => [{ type: 'text', text: `[image ${index + 1}]` }, image]),
  ]
}

function renderContent(message: JsonObject, images: ImageBlock[]): string {
  const blocks = Array.isArray(message.content) ? message.content : []
  const parts = blocks.flatMap((value) => {
    const block = record(value)
    if (!block) return []
    switch (block.type) {
      case 'text':
        return typeof block.text === 'string' ? [block.text] : []
      case 'image':
        if (typeof block.data !== 'string' || !block.data || typeof block.mime !== 'string') return ['[image omitted]']
        images.push({ type: 'image', mimeType: block.mime, data: block.data })
        return [`[image ${images.length}]`]
      case 'file':
        return [`[file omitted${typeof block.name === 'string' ? `: ${block.name}` : ''}]`]
      case 'function_call':
        return [
          `[called ${String(block.function_id)} (call ${String(block.id)}) with ${safeJson(block.arguments ?? {})}]`,
        ]
      case 'function_result':
        return [
          resultText(
            String(block.function_call_id ?? '?'),
            undefined,
            block.is_error === true,
            renderNested(block.content, images),
          ),
        ]
      default:
        return [] // thinking and redacted blocks are the model's own scratch space
    }
  })
  if (message.role === 'function_result') {
    const name = typeof message.function_id === 'string' ? message.function_id : undefined
    return resultText(String(message.function_call_id ?? '?'), name, message.is_error === true, parts.join('\n'))
  }
  if (message.role === 'custom' && typeof message.display === 'string') parts.unshift(message.display)
  return parts.join('\n')
}

function resultText(callId: string, name: string | undefined, isError: boolean, text: string): string {
  return `[${isError ? 'error from' : 'result of'} ${name ?? 'function'} (call ${callId})]\n${text}`
}

function renderNested(content: unknown, images: ImageBlock[]): string {
  return Array.isArray(content) ? renderContent({ content }, images) : safeJson(content)
}

function parseStreamInput(body: JsonObject, writer: ProviderWriter): StreamInput | null {
  if (typeof body.model !== 'string' || !body.model || !Array.isArray(body.messages)) return null
  return {
    writer,
    model: body.model,
    systemPrompt: typeof body.system_prompt === 'string' ? body.system_prompt : undefined,
    messages: body.messages.map((message) => record(message)).filter((m): m is JsonObject => m !== null),
    tools: (Array.isArray(body.tools) ? body.tools : []).flatMap((value) => {
      const tool = record(value)
      return tool && typeof tool.name === 'string' && tool.name
        ? [
            {
              name: tool.name,
              description: typeof tool.description === 'string' ? tool.description : undefined,
              parameters: tool.parameters,
            },
          ]
        : []
    }),
    thinkingLevel: typeof body.thinking_level === 'string' ? body.thinking_level : undefined,
    resolutionKey: typeof body.resolution_key === 'string' ? body.resolution_key : undefined,
  }
}

function providerWriter(value: unknown): ProviderWriter {
  const writer = record(value) as ProviderWriter | null
  if (!writer || typeof writer.sendMessage !== 'function' || typeof writer.close !== 'function') {
    throw new Error('provider stream requires a writable channel (writer_ref)')
  }
  return writer
}

function record(value: unknown): JsonObject | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as JsonObject) : null
}

function safeJson(value: unknown): string {
  try {
    return JSON.stringify(value) ?? 'null'
  } catch {
    return '[unserializable]'
  }
}

function errorText(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

async function settleWithin(promises: Promise<unknown>[], timeoutMs: number): Promise<void> {
  if (promises.length === 0) return
  let timer: NodeJS.Timeout | undefined
  await Promise.race([
    Promise.allSettled(promises),
    new Promise<void>((resolve) => {
      timer = setTimeout(resolve, timeoutMs)
    }),
  ])
  if (timer) clearTimeout(timer)
}
