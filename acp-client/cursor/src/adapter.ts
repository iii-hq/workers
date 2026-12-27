import { mkdtempSync, rmSync } from 'node:fs'
import { mkdir } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { isAbsolute, join } from 'node:path'
import { setImmediate, setTimeout as wait } from 'node:timers/promises'
import type {
  AuthenticateRequest,
  InitializeResponse,
  NewSessionRequest,
  NewSessionResponse,
  PromptRequest,
  PromptResponse,
  RequestError,
  ResumeSessionRequest,
  SessionNotification,
  SetSessionConfigOptionRequest,
  SetSessionConfigOptionResponse,
} from '@agentclientprotocol/sdk'
import { fromCursor, refused, SIGN_IN, signInNeeded, unknownSession } from './errors.ts'
import { findLibrary, loadLibrary, SDK_VERSION, stateFolder } from './library.ts'
import { messageOf } from './message.ts'
import { type Model, readModels, Selection } from './models.ts'
import { hideKey } from './output.ts'
import type { AgentOptions, CursorAgent, ModelSelection, Sdk, SqliteModule, Store } from './sdk.ts'
import { runTurn } from './turn.ts'

const NAME = 'Grok Build (Cursor)'
const FULL_ONLY = `${NAME} can't ask before each step yet, so it runs on Full only. Nothing was started.`
const PROBE_ONLY = `This session only tells what ${NAME} offers. It takes no messages and can't be opened again.`
/** What of Cursor's own settings a chat loads: hooks, rules and MCP servers among them. */
const SETTINGS = ['project', 'user', 'team', 'mdm', 'plugins']
/** How long a new session waits for Cursor's list of models; a later one is told as a change. */
const MODELS_MS = 4000
/** `authenticate` with this method takes the key from `_meta["api-key"].apiKey`. */
const KEY_METHOD = 'api-key'
/** The worker stops the process 3 s after it asked it to end. */
const CLOSE_MS = 2500

interface Session {
  agent: CursorAgent
  cwd: string
  selection: Selection
  /** Opened to read the options: it takes no message. */
  probe: boolean
  /** The running turn's. */
  stop?: AbortController
  /** The last run never said it was over. */
  stuck: boolean
}

type Meta = Record<string, unknown> | null | undefined

function metaField(meta: Meta, group: string, name: string): unknown {
  return (meta?.[group] as Record<string, unknown> | undefined)?.[name]
}

/** The sessions of one connection. Every method answers an ACP request or throws an ACP error. */
export class Adapter {
  private key: string | undefined
  private readonly sessions = new Map<string, Session>()
  private readonly stores = new Map<string, Store>()
  /** The account's models, asked once; none when Cursor doesn't say, an error when it refuses the key. */
  private models: Promise<Model[]> | undefined
  /** Where probes are kept, until the process ends. */
  private probes: string | undefined

  constructor(private readonly notify: (update: SessionNotification) => Promise<void>) {}

  initialize(): InitializeResponse {
    findLibrary()
    return {
      protocolVersion: 1,
      agentInfo: { name: 'grok-build-cursor', title: NAME, version: SDK_VERSION },
      agentCapabilities: { promptCapabilities: { image: true }, sessionCapabilities: { resume: {}, close: {} } },
      authMethods: [{ id: KEY_METHOD, name: 'Cursor key', _meta: { [KEY_METHOD]: {} } }],
    }
  }

  authenticate({ methodId, _meta }: AuthenticateRequest): void {
    const key = metaField(_meta, KEY_METHOD, 'apiKey')
    if (methodId !== KEY_METHOD || typeof key !== 'string' || !/^[\x21-\x7e]{8,}$/.test(key)) {
      throw refused(`${NAME} got no usable key.`)
    }
    if (this.key !== undefined) throw refused(`${NAME} already has a key. Start it again to use another one.`)
    this.key = key
    hideKey(key)
  }

  /** A new session, or the one with `id` from an earlier process, with every option given again. */
  async open(request: NewSessionRequest | ResumeSessionRequest, id?: string): Promise<NewSessionResponse> {
    const probe = metaField(request._meta, 'iii', 'probe') === true
    if (id !== undefined && (probe || this.sessions.get(id)?.probe)) throw refused(PROBE_ONLY)
    if (!probe && metaField(request._meta, 'iii', 'mode') !== 'full') throw refused(FULL_ONLY)
    if (this.key === undefined) throw signInNeeded(`${NAME} needs you to sign in to Cursor.`)
    if (!isAbsolute(request.cwd)) throw refused('The folder must be a full path.')
    if (request.mcpServers?.length) throw refused(`${NAME} takes no MCP servers from iii yet.`)
    // Cursor would open one of its cloud agents for such an id.
    if (id?.startsWith('bc-')) throw unknownSession()
    if (id !== undefined && this.sessions.has(id)) await this.close(id)
    try {
      const { Agent, Cursor, SqliteLocalAgentStore } = await loadLibrary()
      this.models ??= listModels(Cursor, this.key)
      const selection = new Selection()
      const models = await Promise.race([this.models, wait(MODELS_MS, undefined, { ref: false })])
      if (models) selection.learn(models)
      const stateRoot = probe ? this.probeFolder() : stateFolder()
      const store = await this.store(SqliteLocalAgentStore, { workspaceRef: request.cwd, stateRoot })
      const options = optionsOf(request.cwd, this.key, selection.sent, store, probe ? [] : SETTINGS)
      const agent = await (id === undefined ? Agent.create(options) : Agent.resume(id, options))
      const session = { agent, cwd: request.cwd, selection, probe, stuck: false }
      this.sessions.set(agent.agentId, session)
      if (!models) void this.tellLate(this.models, session)
      return { sessionId: agent.agentId, configOptions: selection.options }
    } catch (error) {
      throw fromCursor(error)
    }
  }

  /** Tells a session its options once a slow list is there, after the answer that opened it. */
  private async tellLate(list: Promise<Model[]>, session: Session): Promise<void> {
    // Refused this late: the first message says so.
    const models = await list.catch(() => [])
    await setImmediate()
    const sessionId = session.agent.agentId
    if (!models.length || this.sessions.get(sessionId) !== session) return
    session.selection.learn(models)
    const configOptions = session.selection.options ?? []
    await this.notify({ sessionId, update: { sessionUpdate: 'config_option_update', configOptions } }).catch(() => {})
  }

  setOption({ sessionId, configId, value }: SetSessionConfigOptionRequest): SetSessionConfigOptionResponse {
    const session = this.sessions.get(sessionId)
    if (!session) throw unknownSession()
    session.selection.set(configId, value)
    return { configOptions: session.selection.options ?? [] }
  }

  /** A temporary folder, gone with the process however it ends. */
  private probeFolder(): string {
    if (this.probes === undefined) {
      const folder = mkdtempSync(join(tmpdir(), 'iii-cursor-probe-'))
      process.on('exit', () => rmSync(folder, { recursive: true, force: true }))
      this.probes = folder
    }
    return this.probes
  }

  /** The SDK's store for a folder, opened once. */
  private async store(
    sqlite: SqliteModule['SqliteLocalAgentStore'],
    at: { workspaceRef: string; stateRoot: string },
  ): Promise<Store> {
    await mkdir(at.stateRoot, { recursive: true, mode: 0o700 })
    const key = JSON.stringify([at.stateRoot, at.workspaceRef])
    const store = this.stores.get(key) ?? (await sqlite.open(at))
    this.stores.set(key, store)
    return store
  }

  async prompt({ sessionId, prompt }: PromptRequest): Promise<PromptResponse> {
    const session = this.sessions.get(sessionId)
    if (!session) throw unknownSession()
    if (session.probe) throw refused(PROBE_ONLY)
    if (session.stop) throw refused(`${NAME} is still working on the message before.`)
    const message = messageOf(prompt)
    const stop = new AbortController()
    session.stop = stop
    try {
      const { stopReason, over } = await runTurn({
        agent: session.agent,
        cwd: session.cwd,
        message,
        model: session.selection.sent,
        force: session.stuck,
        stop: stop.signal,
        say: (update) => this.notify({ sessionId, update }),
      })
      session.stuck = !over
      return { stopReason }
    } finally {
      session.stop = undefined
    }
  }

  cancel(sessionId: string): void {
    this.sessions.get(sessionId)?.stop?.abort()
  }

  /** Closes a session; `reason` is what its running turn fails with, else it counts as stopped. */
  async close(sessionId: string, reason?: RequestError): Promise<void> {
    const session = this.sessions.get(sessionId)
    if (!session) return
    this.sessions.delete(sessionId)
    session.stop?.abort(reason)
    await inTime(session.agent[Symbol.asyncDispose]())
  }

  /** Ends every agent, and with it the commands it left running. */
  async closeAll(reason?: RequestError): Promise<void> {
    await inTime(
      (async () => {
        await Promise.all([...this.sessions.keys()].map((id) => this.close(id, reason)))
        await Promise.all([...this.stores.values()].map((store) => store.dispose()))
      })(),
    )
  }
}

/** Every option of an agent, none left to the SDK's defaults. */
function optionsOf(
  cwd: string,
  apiKey: string,
  model: ModelSelection,
  store: Store,
  settingSources: string[],
): AgentOptions {
  return {
    apiKey,
    model,
    // Nothing here can answer it, so the agent asks in its text.
    disallowedTools: ['askQuestion'],
    local: { cwd, settingSources, sandboxOptions: { enabled: false }, autoReview: false, store },
  }
}

/**
 * The account's models; an empty list when Cursor can't tell, and the chat runs
 * on what Cursor picks. A key Cursor refuses is told: no message would run either.
 */
async function listModels(cursor: Sdk['Cursor'], apiKey: string): Promise<Model[]> {
  try {
    return readModels(await cursor.models.list({ apiKey }))
  } catch (error) {
    const told = fromCursor(error)
    if (told.code === SIGN_IN) throw told
    console.error('models:', told.message)
    return []
  }
}

/** Waits for `work` as long as the worker leaves us; its failure changes nothing. */
async function inTime(work: Promise<void>): Promise<void> {
  const { promise, resolve } = Promise.withResolvers<void>()
  const timer = setTimeout(resolve, CLOSE_MS)
  await Promise.race([work.catch((error) => console.error('close:', fromCursor(error).message)), promise])
  clearTimeout(timer)
}
