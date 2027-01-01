import type { IIIConnectionState, ISdk } from 'iii-browser-sdk'

/**
 * An engine in the page's memory: the functions of `register`, called and
 * observed as the real one does it. Every successful call reaches the
 * observers of its function whose filters match, so a change event is a call
 * of the event's function (`fire`).
 */

export type Payload = Record<string, unknown>
// biome-ignore lint/suspicious/noExplicitAny: payloads are checked by the app, not here
export type Handler = (input: any) => unknown

interface ObserverRow {
  id: string
  source: string
  filters: Payload
  target: string
}

/** An error as the engine answers it. */
export class EngineError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message)
    this.name = 'InvocationError'
  }
}

function read(record: Payload, path: string): unknown {
  let value: unknown = record
  for (const key of path.split('.')) {
    if (value === null || typeof value !== 'object') return undefined
    value = (value as Payload)[key]
  }
  return value
}

function matches(filters: Payload, record: Payload): boolean {
  return Object.entries(filters).every(([path, clause]) => {
    const value = read(record, path)
    const operators =
      clause !== null && typeof clause === 'object' && !Array.isArray(clause)
        ? Object.entries(clause)
        : [['$eq', clause] as const]
    return operators.every(([operator, wanted]) => {
      switch (operator) {
        case '$eq':
          return value === wanted
        case '$ne':
          return value !== wanted
        case '$in':
          return Array.isArray(wanted) && wanted.includes(value)
        case '$exists':
          return (value !== undefined) === wanted
        default:
          return true
      }
    })
  })
}

const copy = <T>(value: T): T =>
  value === undefined ? value : structuredClone(value)

export class FakeEngine {
  private readonly functions = new Map<string, Handler>()
  private readonly page = new Map<string, Handler>()
  private readonly observers = new Map<string, ObserverRow>()
  private readonly watchers = new Set<(state: IIIConnectionState) => void>()
  private readonly missing = new Set<string>()
  private readonly observed = new Map<string, (send: Handler) => void>()
  private state: IIIConnectionState = 'connected'
  private nextObserver = 1

  /** Functions of the engine. A later row replaces an earlier one. */
  register(functions: Record<string, Handler>): void {
    for (const [id, handler] of Object.entries(functions))
      this.functions.set(id, handler)
  }

  /** Functions this scene runs without. */
  unregister(test: (id: string) => boolean): void {
    for (const id of [...this.functions.keys()])
      if (test(id)) this.functions.delete(id)
  }

  ids(): string[] {
    return [...this.functions.keys()]
  }

  /** Functions the app asked for and this engine does not have. */
  asked(): string[] {
    return [...this.missing].sort()
  }

  /** Runs when the page starts to observe `id`, with a way to answer it. */
  onObserved(id: string, run: (send: Handler) => void): void {
    this.observed.set(id, run)
  }

  /** An event: every observer of `id` whose filters match hears it. */
  fire(id: string, event: Payload): void {
    if (this.state !== 'connected') return
    this.notify(id, event, event)
  }

  setState(state: IIIConnectionState): void {
    this.state = state
    for (const watcher of [...this.watchers]) watcher(state)
  }

  private notify(id: string, input: unknown, output: unknown): void {
    const record = { input, output } as Payload
    for (const row of [...this.observers.values()]) {
      if (row.source === id && matches(row.filters, record))
        this.deliver(row, input, output)
    }
  }

  private deliver(row: ObserverRow, input: unknown, output: unknown): void {
    const observed = {
      observer_id: row.id,
      function_id: row.source,
      status: 'success',
      input: copy(input),
      output: copy(output),
    }
    setTimeout(() => void this.page.get(row.target)?.(observed), 0)
  }

  async call(id: string, payload: unknown, timeoutMs = 30_000) {
    if (this.state !== 'connected') {
      await new Promise((resolve) => setTimeout(resolve, timeoutMs))
      throw new EngineError('TIMEOUT', `Invocation of ${id} timed out`)
    }
    // A turn of the event loop, so a loading state is real but short.
    await new Promise((resolve) => setTimeout(resolve, 0))
    const handler = this.functions.get(id) ?? this.page.get(id)
    if (!handler) {
      if (!this.missing.has(id)) {
        this.missing.add(id)
        console.info(`[phone-harness] not registered: ${id}`)
      }
      throw new EngineError('function_not_found', `Function ${id} not found`)
    }
    const input = copy(payload) ?? {}
    const output = copy(await handler(input))
    this.notify(id, input, output)
    return output
  }

  sdk(): ISdk {
    const engine = this
    const sdk = {
      registerFunction(id: string, handler: Handler) {
        engine.page.set(id, handler)
        return {
          id,
          unregister() {
            if (engine.page.get(id) === handler) engine.page.delete(id)
          },
        }
      },
      call(request: {
        function_id: string
        payload?: unknown
        timeoutMs?: number
      }) {
        return engine.call(
          request.function_id,
          request.payload,
          request.timeoutMs,
        )
      },
      observe(
        source: { function_id: string; filters?: Payload },
        target: string,
      ) {
        const row: ObserverRow = {
          id: `obs_${engine.nextObserver++}`,
          source: source.function_id,
          filters: source.filters ?? {},
          target,
        }
        engine.observers.set(row.id, row)
        engine.observed.get(row.source)?.((event) => {
          engine.deliver(row, event, event)
        })
        return {
          id: row.id,
          state: 'active',
          async dispose() {
            engine.observers.delete(row.id)
          },
        }
      },
      addConnectionStateListener(
        listener: (state: IIIConnectionState) => void,
      ) {
        engine.watchers.add(listener)
        listener(engine.state)
        return () => engine.watchers.delete(listener)
      },
      getConnectionState: () => engine.state,
      async shutdown() {
        engine.observers.clear()
        engine.page.clear()
      },
    }
    return sdk as unknown as ISdk
  }
}
