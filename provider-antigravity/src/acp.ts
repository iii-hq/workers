import { type ChildProcessWithoutNullStreams, spawn } from 'node:child_process'
import { writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import type { AgentFunction, TurnOptions, Usage } from './types.ts'

const KILL_GRACE_MS = 3_000
const STDERR_TAIL_BYTES = 4_096
/** Parallel calls are announced within milliseconds of each other: this much quiet ends the batch. */
const CALL_BATCH_QUIET_MS = 300
// From source the stub is mcp-stub.ts; scripts/build-bundle.mjs ships it as mcp-stub.mjs beside index.mjs.
const MCP_STUB = fileURLToPath(
  new URL(import.meta.url.endsWith('.ts') ? './mcp-stub.ts' : './mcp-stub.mjs', import.meta.url),
)
const MCP_SERVER_NAME = 'iii'

type JsonObject = Record<string, unknown>

export type AcpTurnOptions = Pick<
  TurnOptions,
  'prompt' | 'tools' | 'signal' | 'onText' | 'onThinking' | 'onCall' | 'onToolAttempt'
> & {
  bin: string
  args: string[]
  /** Fresh workspace for this turn; the MCP stub's tool list is written here. */
  cwd: string
  env: NodeJS.ProcessEnv
  /** `session/set_model` before prompting; unset keeps the agent's own model. */
  modelId?: string
  /** `_meta` of `session/new`: where agy takes extra system instructions. */
  sessionMeta?: JsonObject
  /** The name the agent gives tool `name` of the MCP server `iii` (agy: `mcp_iii_<name>`). */
  mcpToolName: (name: string) => string
  /** The session id, once `session/new` returns it. */
  onSession?: (sessionId: string) => void
}

export type AcpTurnResult =
  | { kind: 'done'; stopReason: string; usage?: Usage; calls: number }
  | { kind: 'aborted' }
  /** `rpcError`: the agent answered with an error; otherwise it died or never started. */
  | { kind: 'failed'; message: string; rpcError: boolean; stderr: string; spawnError?: NodeJS.ErrnoException }

/** iii function ids use `::`; tool names may not. Same encoding as llm-router's provider scaffold. */
export function encodeToolName(name: string): string {
  return name.replaceAll('::', '__')
}

/**
 * One prompt turn against a fresh ACP agent process.
 *
 * The caller's functions reach the model as tools of a stub MCP server, so it calls them natively.
 * The agent's deny-all hook blocks every tool call; each blocked call to a stub tool becomes an
 * `onCall`, and once the batch of parallel calls is complete the turn is cancelled, so the model
 * never spends a step reacting to the block. The caller runs the calls and sends their results in
 * the next turn's history.
 */
export async function runAcpTurn(options: AcpTurnOptions): Promise<AcpTurnResult> {
  const toolByAgentName = new Map(
    options.tools.map((tool) => [options.mcpToolName(encodeToolName(tool.name)), tool.name]),
  )
  const mcpServers = options.tools.length > 0 ? [await stubServer(options.cwd, options.tools)] : []
  if (options.signal.aborted) return { kind: 'aborted' }

  const agent = new AcpProcess(options.bin, options.args, options.cwd, options.env)
  let sessionId = ''
  let cancelled = false
  let calls = 0
  let quiet: NodeJS.Timeout | undefined
  const handled = new Set<string>()

  const cancel = () => {
    clearTimeout(quiet)
    if (cancelled || !sessionId) return
    cancelled = true
    agent.notify('session/cancel', { sessionId })
  }
  const onAbort = () => void agent.kill()
  options.signal.addEventListener('abort', onAbort, { once: true })

  /** A tool call the agent announced, updated or asked permission for. */
  const toolCall = (call: JsonObject | null) => {
    if (!call) return
    const id = String(call.toolCallId ?? '')
    // `name` is agy's extension; plain ACP only has the human `title`.
    const name = String(call.name ?? call.title ?? '')
    const target = toolByAgentName.get(name)
    if (target === undefined) {
      if (id && !handled.has(id)) {
        handled.add(id)
        options.onToolAttempt(name || 'unknown')
      }
      return
    }
    const args = record(call.rawInput)
    if (id && !handled.has(id) && args) {
      handled.add(id)
      const { toolSummary: _summary, ...rest } = args // agy adds a UI summary to every call
      calls += 1
      options.onCall(target, rest)
    }
    if (calls > 0) {
      clearTimeout(quiet)
      quiet = setTimeout(cancel, CALL_BATCH_QUIET_MS)
    }
  }

  agent.onNotification = (method, params) => {
    if (method !== 'session/update') return
    const update = record(record(params)?.update)
    const kind = update?.sessionUpdate
    if (kind === 'tool_call' || kind === 'tool_call_update') return toolCall(update)
    if (kind !== 'agent_message_chunk' && kind !== 'agent_thought_chunk') return
    const text = record(update?.content)?.text
    if (typeof text !== 'string' || !text) return
    // After its calls the model only reacts to the block: that step is not part of this turn.
    if (calls > 0) return cancel()
    if (kind === 'agent_message_chunk') options.onText(text)
    else options.onThinking(text)
  }

  agent.onRequest = (method, params) => {
    if (method !== 'session/request_permission') throw new Error(`${method} is not supported by this client`)
    // A second layer behind the hook: nothing the agent asks to run is allowed.
    const request = record(params)
    toolCall(record(request?.toolCall))
    const choices = Array.isArray(request?.options) ? request.options.map(record) : []
    const reject = choices.find((choice) => String(choice?.kind ?? '').startsWith('reject'))
    return { outcome: reject ? { outcome: 'selected', optionId: reject.optionId } : { outcome: 'cancelled' } }
  }

  try {
    await agent.request('initialize', {
      protocolVersion: 1,
      clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      clientInfo: { name: 'iii-provider-antigravity', version: '0.1.0' },
    })
    const session = record(
      await agent.request('session/new', {
        cwd: options.cwd,
        mcpServers,
        ...(options.sessionMeta ? { _meta: options.sessionMeta } : {}),
      }),
    )
    sessionId = typeof session?.sessionId === 'string' ? session.sessionId : ''
    if (!sessionId) throw new AcpError('session/new returned no sessionId')
    options.onSession?.(sessionId)
    if (options.modelId) await agent.request('session/set_model', { sessionId, modelId: options.modelId })
    const result = record(await agent.request('session/prompt', { sessionId, prompt: options.prompt }))
    if (options.signal.aborted) return { kind: 'aborted' }
    return { kind: 'done', stopReason: String(result?.stopReason ?? 'end_turn'), usage: acpUsage(result?.usage), calls }
  } catch (error) {
    if (options.signal.aborted) return { kind: 'aborted' }
    // The calls are complete and already streamed; the failure belongs to the step after them.
    if (calls > 0) return { kind: 'done', stopReason: 'cancelled', calls }
    return {
      kind: 'failed',
      message: error instanceof Error ? error.message : String(error),
      rpcError: error instanceof AcpError,
      stderr: agent.stderr,
      spawnError: agent.spawnError,
    }
  } finally {
    clearTimeout(quiet)
    options.signal.removeEventListener('abort', onAbort)
    await agent.kill()
  }
}

async function stubServer(cwd: string, tools: AgentFunction[]): Promise<JsonObject> {
  const file = join(cwd, 'iii-tools.json')
  const declared = tools.map((tool) => ({
    name: encodeToolName(tool.name),
    description: tool.description ?? '',
    inputSchema: record(tool.parameters) ?? { type: 'object', properties: {} },
  }))
  await writeFile(file, JSON.stringify(declared))
  return { name: MCP_SERVER_NAME, command: process.execPath, args: [MCP_STUB, file], env: [] }
}

function acpUsage(value: unknown): Usage | undefined {
  const usage = record(value)
  if (!usage) return undefined
  const pick = (key: string) => (typeof usage[key] === 'number' ? (usage[key] as number) : undefined)
  const out: Usage = {
    input: pick('inputTokens'),
    output: pick('outputTokens'),
    cache_read: pick('cachedReadTokens'),
    reasoning: pick('thoughtTokens'),
  }
  for (const key of Object.keys(out) as Array<keyof Usage>) if (out[key] === undefined) delete out[key]
  return out
}

/** A JSON-RPC error the agent answered with, as opposed to the agent dying. */
export class AcpError extends Error {}

/**
 * The agent process and its newline-delimited JSON-RPC over stdio. It runs detached, in its own
 * session with no controlling terminal, so a lost login fails fast instead of waiting on a TTY;
 * signals go to its whole group, which also reaches the MCP stub it launched.
 */
class AcpProcess {
  private readonly child: ChildProcessWithoutNullStreams
  private readonly pending = new Map<number, { resolve: (value: unknown) => void; reject: (error: Error) => void }>()
  private readonly exited: Promise<void>
  private nextId = 1
  private closed = false
  stderr = ''
  spawnError?: NodeJS.ErrnoException
  onNotification: (method: string, params: unknown) => void = () => undefined
  onRequest: (method: string, params: unknown) => unknown = (method) => {
    throw new Error(`${method} is not supported`)
  }

  constructor(bin: string, args: string[], cwd: string, env: NodeJS.ProcessEnv) {
    this.child = spawn(bin, args, { cwd, env, stdio: ['pipe', 'pipe', 'pipe'], detached: true })
    this.child.on('error', (error: NodeJS.ErrnoException) => {
      this.spawnError = error
    })
    this.child.stdin.on('error', () => undefined) // EPIPE when the agent dies; 'close' reports it
    this.child.stderr.on('data', (chunk: Buffer) => {
      const text = this.stderr + chunk.toString()
      this.stderr = text.length > STDERR_TAIL_BYTES ? text.slice(-STDERR_TAIL_BYTES) : text
    })
    createInterface({ input: this.child.stdout }).on('line', (line) => this.handle(line))
    this.exited = new Promise((resolve) => {
      this.child.on('close', (code, signal) => {
        this.closed = true
        const reason = this.spawnError?.message ?? `agent exited with ${signal ?? code}`
        const detail = this.stderr.trim() ? `${reason}: ${this.stderr.trim()}` : reason
        for (const { reject } of this.pending.values()) reject(new Error(detail))
        this.pending.clear()
        resolve()
      })
    })
  }

  request(method: string, params: unknown): Promise<unknown> {
    if (this.closed) return Promise.reject(new Error(`agent exited before ${method}`))
    const id = this.nextId++
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject })
      this.write({ jsonrpc: '2.0', id, method, params })
    })
  }

  notify(method: string, params: unknown): void {
    this.write({ jsonrpc: '2.0', method, params })
  }

  async kill(): Promise<void> {
    if (!this.closed) {
      this.child.stdin.end()
      this.signal('SIGTERM')
      const timer = setTimeout(() => this.signal('SIGKILL'), KILL_GRACE_MS)
      await this.exited
      clearTimeout(timer)
    }
  }

  private signal(signal: NodeJS.Signals): void {
    try {
      if (this.child.pid) process.kill(-this.child.pid, signal)
    } catch {
      // already gone
    }
  }

  private write(message: JsonObject): void {
    if (!this.closed && this.child.stdin.writable) this.child.stdin.write(`${JSON.stringify(message)}\n`)
  }

  private handle(line: string): void {
    let message: JsonObject | null
    try {
      message = record(JSON.parse(line))
    } catch {
      return // agy may log non-JSON lines
    }
    if (!message) return
    const { id, method } = message
    if (typeof method === 'string') {
      if (id === undefined) {
        this.onNotification(method, message.params)
        return
      }
      try {
        this.write({ jsonrpc: '2.0', id, result: this.onRequest(method, message.params) })
      } catch (error) {
        this.write({ jsonrpc: '2.0', id, error: { code: -32601, message: String((error as Error).message ?? error) } })
      }
      return
    }
    const waiter = typeof id === 'number' ? this.pending.get(id) : undefined
    if (!waiter) return
    this.pending.delete(id as number)
    const error = record(message.error)
    if (error) {
      const data = error.data === undefined ? '' : ` ${JSON.stringify(error.data)}`
      waiter.reject(new AcpError(`${String(error.message ?? 'agent error')}${data}`))
    } else waiter.resolve(message.result)
  }
}

function record(value: unknown): JsonObject | null {
  return value && typeof value === 'object' && !Array.isArray(value) ? (value as JsonObject) : null
}
