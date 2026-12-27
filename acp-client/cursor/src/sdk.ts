/**
 * The parts of `@cursor/sdk` this adapter uses, written from its public
 * documentation. The package is not a dependency: the person has it
 * downloaded, and `library.ts` loads it.
 */

export interface Store {
  dispose(): Promise<void>
}

export interface ModelSelection {
  id: string
}

export interface AgentOptions {
  apiKey: string
  model: ModelSelection
  disallowedTools: string[]
  local: {
    cwd: string
    settingSources: string[]
    sandboxOptions: { enabled: boolean }
    autoReview: boolean
    store: Store
  }
}

export interface SendOptions {
  model: ModelSelection
  /** Awaited before the next update. What an update holds is read as unknown. */
  onDelta: (args: { update: unknown }) => Promise<void>
  local?: { force: boolean }
}

export interface RunResult {
  status: 'finished' | 'error' | 'cancelled'
  error?: { message: string; code?: string }
}

export interface Run {
  wait(): Promise<RunResult>
  cancel(): Promise<void>
}

export interface CursorAgent {
  readonly agentId: string
  send(message: string, options: SendOptions): Promise<Run>
  /** What `close()` starts, awaited: it also stops the agent's background commands. */
  [Symbol.asyncDispose](): Promise<void>
}

export interface Sdk {
  Agent: {
    create(options: AgentOptions): Promise<CursorAgent>
    resume(agentId: string, options: AgentOptions): Promise<CursorAgent>
  }
}

/** `@cursor/sdk/sqlite` */
export interface SqliteModule {
  SqliteLocalAgentStore: {
    open(options: { workspaceRef: string; stateRoot: string }): Promise<Store>
  }
}
