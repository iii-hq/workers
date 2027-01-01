/**
 * The turn loop of iii's harness (harness/src/functions/turn.rs), in TypeScript, for one session in one tab. It
 * goes the same way round: what a person sends is appended to the session, and then, step by step, a context is
 * assembled, the router streams a reply, the reply is appended and its function calls are dispatched, until a
 * reply asks for none. A message that arrives while a turn runs joins it; Stop ends it and keeps what is there.
 *
 * What it leaves out is what a tab has no use for: the engine, the queue its steps are in, restarts, approvals,
 * sub-agents, budgets and hooks.
 */

import { type Answer, type Desk, dispatch, FUNCTIONS } from './functions'
import {
  type Call,
  type Delta,
  type Effort,
  type Entry,
  type Provider,
  ProviderError,
  type Reply,
  type Result,
  type Usage,
  type WorkerId,
} from './types'

/** The harness's cap is 500 steps; a page that spends a visitor's money stops sooner. */
export const MAX_STEPS = 24
/** The waits before a reply that a busy provider or a lost connection cut is asked for again. */
export const RETRY_WAITS_MS = [2_000, 8_000, 30_000]

export type Status = 'idle' | 'running' | 'waiting' | 'done' | 'stopped' | 'failed'

/** A call between workers, as the trace shows it. */
export interface Hop {
  n: number
  worker: WorkerId
  fn: string
  /** What it was about, in a few words. */
  note: string
  at: number
  /** Null while it runs. */
  ms: number | null
  failed: boolean
}

/** The reply being written. */
export interface Draft {
  text: string
  thinking: string
  calls: { fn: string; json: string }[]
}

export interface SessionState {
  status: Status
  /** The worker something is happening in. */
  active: WorkerId | null
  entries: Entry[]
  draft: Draft | null
  hops: Hop[]
  usage: Usage
  /** Why it failed or waits, in words for a person. */
  problem: { kind: ProviderError['kind'] | 'steps' | 'length' | 'refusal'; text: string } | null
  /** When a busy provider is asked again, epoch ms. */
  retryAt: number | null
}

export interface HarnessOptions {
  provider: Provider
  model: string
  effort: Effort
  desk: Desk
  /** The instructions, made when the first context is assembled. */
  system: () => Promise<string>
  onState: (state: SessionState) => void
  /** The waits between retries (tests make them short). */
  waits?: number[]
}

const NOTHING: Usage = { input: 0, cached: 0, output: 0 }
const isAbort = (err: unknown) => err instanceof Error && err.name === 'AbortError'

export class Harness {
  state: SessionState = {
    status: 'idle',
    active: null,
    entries: [],
    draft: null,
    hops: [],
    usage: NOTHING,
    problem: null,
    retryAt: null,
  }
  private options: HarnessOptions
  private abort: AbortController | null = null
  private ids = 0
  /** Said while a turn runs: it joins the turn at its next step. */
  private steering: { text: string; note?: string }[] = []

  constructor(options: HarnessOptions) {
    this.options = options
  }

  /** The next steps use another model of the same provider. */
  use(model: string, effort: Effort): void {
    this.options = { ...this.options, model, effort }
  }

  get running(): boolean {
    return this.abort !== null
  }

  private set(patch: Partial<SessionState>): void {
    this.state = { ...this.state, ...patch }
    this.options.onState(this.state)
  }

  private append(entry: Entry): void {
    this.set({ entries: [...this.state.entries, entry] })
  }

  private id(kind: string): string {
    return `${kind}-${++this.ids}`
  }

  /** Runs `work` as a call to `fn` of `worker`, in the trace. */
  private async hop<T>(worker: WorkerId, fn: string, note: string, work: (say: (note: string) => void) => Promise<T>) {
    const n = this.state.hops.length
    const at = Date.now()
    const change = (patch: Partial<Hop>) =>
      this.set({ hops: this.state.hops.map((h) => (h.n === n ? { ...h, ...patch } : h)) })
    this.set({ active: worker, hops: [...this.state.hops, { n, worker, fn, note, at, ms: null, failed: false }] })
    try {
      const out = await work((note) => change({ note }))
      change({ ms: Date.now() - at })
      return out
    } catch (err) {
      change({ ms: Date.now() - at, failed: true })
      throw err
    }
  }

  /** `harness::send`: starts a turn, or joins the one that runs. */
  async send(text: string, note?: string): Promise<void> {
    const said = { text: text.trim(), note }
    if (!said.text) return
    if (this.running) {
      this.steering.push(said)
      await this.hop('harness', 'harness::send', 'joins the turn that runs', async () => {})
      return
    }
    await this.turn(said)
  }

  /** The last turn failed: its step is taken again, over what the session holds. */
  async retry(): Promise<void> {
    if (!this.running) await this.turn(null)
  }

  /** `harness::stop`: the reply being written is let go, what was appended stays. */
  stop(): void {
    this.steering = []
    this.abort?.abort()
  }

  private async turn(said: { text: string; note?: string } | null): Promise<void> {
    const abort = new AbortController()
    this.abort = abort
    this.set({ status: 'running', problem: null, retryAt: null })
    try {
      if (said !== null) {
        await this.hop('harness', 'harness::send', 'starts a turn', async () => {})
        await this.keep({ role: 'user', id: this.id('user'), ...said })
      }
      for (let step = 1; ; step++) {
        if (step > MAX_STEPS) {
          const text = `The turn stopped after ${MAX_STEPS} steps. Send a message to go on.`
          this.set({ status: 'failed', problem: { kind: 'steps', text } })
          return
        }
        for (const more of this.steering.splice(0)) await this.keep({ role: 'user', id: this.id('user'), ...more })
        const reply = await this.generate(abort.signal)
        // Only a reply that ended by calling has calls that are whole.
        const calls = reply.stop === 'calls' ? reply.calls : []
        if (reply.stop === 'length' || reply.stop === 'refusal') {
          const text =
            reply.stop === 'length'
              ? 'The reply was longer than the model may write. Ask for something smaller.'
              : 'The model declined this one.'
          this.set({ status: 'failed', draft: null, problem: { kind: reply.stop, text } })
          return
        }
        await this.keep({ role: 'assistant', id: this.id('reply'), ...reply, calls })
        this.set({ draft: null })
        if (calls.length) await this.dispatch(calls, abort.signal)
        else if (!this.steering.length) break
      }
      await this.hop('harness', 'harness::on-turn-completed', 'the turn is over', async () => {})
      this.set({ status: 'done' })
    } catch (err) {
      if (isAbort(err) || abort.signal.aborted) this.set({ status: 'stopped' })
      else {
        const kind = err instanceof ProviderError ? err.kind : 'other'
        this.set({ status: 'failed', problem: { kind, text: err instanceof Error ? err.message : String(err) } })
      }
    } finally {
      this.abort = null
      this.set({ active: null, draft: null, retryAt: null })
    }
  }

  private async keep(entry: Entry): Promise<void> {
    const note = { user: 'what you said', assistant: 'the reply', function: 'what the functions answered' }[entry.role]
    await this.hop('session', 'session::append', note, async () => this.append(entry))
  }

  /** One reply of the model, asked for again while the provider is busy. */
  private async generate(signal: AbortSignal): Promise<Reply> {
    const { provider, model, effort, waits = RETRY_WAITS_MS } = this.options
    const system = await this.hop('context', 'context::assemble', 'the guide', async (say) => {
      const text = await this.options.system()
      say(`the guide, ${this.state.entries.length} entries, ${FUNCTIONS.length} functions`)
      return text
    })
    for (let attempt = 0; ; attempt++) {
      this.set({ draft: { text: '', thinking: '', calls: [] } })
      try {
        return await this.hop('router', 'router::chat', model, async (say) => {
          const request = { model, effort, system, functions: FUNCTIONS, entries: this.state.entries }
          const reply = await provider.chat(request, (delta) => this.draw(delta, signal), signal)
          const { usage } = this.state
          this.set({
            usage: {
              input: usage.input + reply.usage.input,
              cached: usage.cached + reply.usage.cached,
              output: usage.output + reply.usage.output,
            },
          })
          say(`${model}, ${count(reply.usage.input)} in, ${count(reply.usage.output)} out`)
          signal.throwIfAborted()
          return reply
        })
      } catch (err) {
        const again = err instanceof ProviderError && (err.kind === 'busy' || err.kind === 'network')
        if (signal.aborted || !again || attempt >= waits.length) throw err
        const wait = Math.max(waits[attempt], err.retryAfter ?? 0)
        this.set({
          status: 'waiting',
          draft: null,
          retryAt: Date.now() + wait,
          problem: { kind: err.kind, text: err.message },
        })
        await sleep(wait, signal)
        this.set({ status: 'running', retryAt: null, problem: null })
      }
    }
  }

  private draw(delta: Delta, signal: AbortSignal): void {
    const draft = this.state.draft
    if (!draft || signal.aborted) return
    if (delta.kind !== 'call') {
      this.set({ draft: { ...draft, [delta.kind]: draft[delta.kind] + delta.text } })
      return
    }
    const calls = [...draft.calls]
    const call = calls[delta.index] ?? { fn: '', json: '' }
    calls[delta.index] = { fn: delta.fn ?? call.fn, json: call.json + delta.json }
    this.set({ draft: { ...draft, calls } })
  }

  /** The calls of a reply, one after the other: two edits of one file can't be made at once. */
  private async dispatch(calls: Call[], signal: AbortSignal): Promise<void> {
    const results: Result[] = []
    for (const call of calls) {
      const spec = FUNCTIONS.find((f) => f.id === call.fn)
      const answer = signal.aborted
        ? { text: 'The person stopped the turn before this ran.', failed: true }
        : await this.hop(spec?.worker ?? 'harness', call.fn, about(call), async (say): Promise<Answer> => {
            try {
              const out = await dispatch(this.options.desk, call.fn, call.input)
              if (spec?.worker === 'app') say(out.failed ? 'it has a problem' : 'it runs')
              return out
            } catch (err) {
              return { text: err instanceof Error ? err.message : String(err), failed: true }
            }
          })
      if (answer.failed)
        this.set({ hops: this.state.hops.map((h, i, all) => (i === all.length - 1 ? { ...h, failed: true } : h)) })
      results.push({ id: call.id, fn: call.fn, ...answer })
    }
    // Every call gets its answer, also after a stop: a provider refuses a session where one is missing.
    await this.keep({ role: 'function', id: this.id('results'), results })
    signal.throwIfAborted()
  }
}

/** What a call is about, for the trace. */
function about(call: Call): string {
  const input = call.input as { title?: unknown; names?: unknown; edits?: unknown }
  if (typeof input?.title === 'string') return input.title
  if (Array.isArray(input?.names)) return input.names.join(', ')
  if (Array.isArray(input?.edits)) return input.edits.length === 1 ? 'one change' : `${input.edits.length} changes`
  return ''
}

/** 1234 → 1.2k */
export function count(n: number): string {
  if (n < 1000) return String(n)
  return n < 100_000 ? `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k` : `${Math.round(n / 1000)}k`
}

export function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((done, fail) => {
    const gone = () => {
      clearTimeout(timer)
      fail(Object.assign(new Error('aborted'), { name: 'AbortError' }))
    }
    if (signal.aborted) return gone()
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', gone)
      done()
    }, ms)
    signal.addEventListener('abort', gone, { once: true })
  })
}
