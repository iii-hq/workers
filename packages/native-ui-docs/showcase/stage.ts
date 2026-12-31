/**
 * What stands in for `@iii-dev/native-ui/testing` when a worker's test world is bundled for the browser
 * (scripts/build-workers.mjs): `createTestHost` keeps what the world was going to give the test host (its
 * calls, its moment, its storage), and the page gives it to the web host instead. So the app of a worker runs
 * here over the same answers its own tests run over.
 */

type Any = any

export class HostError extends Error {
  readonly code: string
  constructor(code: string, message: string) {
    super(message)
    this.name = 'HostError'
    this.code = code
  }
}

/** One thing that went between the app and its worker. */
export interface Wire {
  kind: 'call' | 'event'
  fn: string
  payload: unknown
  /** What a call was answered with, or why it was not. */
  result?: unknown
  error?: string
}

export class Stage {
  readonly options: Any
  readonly ready = { pages: [{ name: 'root' }], widgets: [] }
  readonly requests: Any[] = []
  /** Who listens, by function: the web host's observers. */
  readonly subscriptions = new Map<number, { fn: string; args: Any; emit: (payload: Any) => void }>()
  onWire: (wire: Wire) => void = () => {}
  private readonly from = Date.now()
  private next = 1

  constructor(options: Any) {
    this.options = options
  }

  /** The app's moment: the world's, going on. */
  get now(): number {
    return this.options.now ?? this.from
  }
  get clock(): number {
    return this.now + Date.now() - this.from
  }

  async emitObserved(fn: string, payload: Any): Promise<number> {
    const said = structuredClone(payload ?? null)
    const all = [...this.subscriptions.values()].filter((s) => s.fn === fn)
    if (all.length) this.onWire({ kind: 'event', fn, payload: said })
    for (const s of all) s.emit(said)
    return all.length
  }

  /** The web host's calls: the world's answers, each told on the wire. */
  get calls(): Record<string, (payload: Any) => Promise<unknown>> {
    const answers: Record<string, Any> = this.options.calls ?? {}
    return Object.fromEntries(
      Object.entries(answers).map(([fn, answer]) => [
        fn,
        async (payload: Any) => {
          try {
            const result = await (typeof answer === 'function' ? answer(payload ?? {}, this) : answer)
            this.onWire({ kind: 'call', fn, payload, result })
            // What a write changed is told a moment after its answer (the worlds do it as they settle).
            setTimeout(() => void this.settle(), 0)
            return result === undefined ? null : structuredClone(result)
          } catch (error) {
            this.onWire({ kind: 'call', fn, payload, error: String((error as Error)?.message ?? error) })
            throw error
          }
        },
      ]),
    )
  }

  /** The web host's observers: any function of the worker's can be observed. */
  get observers(): Record<string, Any> {
    return new Proxy(
      {},
      {
        has: (_, fn) => typeof fn === 'string',
        get: (_, fn) =>
          typeof fn === 'string'
            ? (emit: (payload: Any) => void, source: { args: Any }) => {
                const id = this.next++
                this.subscriptions.set(id, { fn, args: source.args, emit })
                return () => this.subscriptions.delete(id)
              }
            : undefined,
      },
    )
  }

  // What the worlds do to a test host and the web host does by itself.
  settle = async (): Promise<void> => {}
  tick = async (_ms?: number): Promise<void> => {}
  press = async (..._at: Any[]): Promise<void> => {}
  mount = async (..._page: Any[]): Promise<number> => 1
  mountWidget = async (..._widget: Any[]): Promise<number> => 1
  findAll = (): Any[] => []
}

export async function createTestHost(options: Any): Promise<Stage> {
  return new Stage(options)
}

/** Something a visitor can make happen in the worker's world. */
export interface Act {
  label: string
  run: () => unknown
  /** The app hears nothing of it: it is opened again to show what changed. */
  reopens?: boolean
}

/** A worker's world, ready for a page to run its app over it. */
export interface Sim {
  stage: Stage
  acts: Act[]
  /** What happens by itself while somebody looks: every `every` ms. */
  beat?: { every: number; run: () => unknown }
}
