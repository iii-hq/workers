import type {
  AgentMessage,
  ContentBlock,
  SessionStatus,
  TranscriptItem,
} from '@/lib/sessions/types'
import type { FakeEngine } from './engine'
import { active, newId, type Row, type World } from './world'

/**
 * Turns. A message starts a scripted answer that reaches the page as a real
 * one does: entries added and updated, statuses, then the end of the turn. A
 * message sent meanwhile waits in the queue; stop ends the turn where it is.
 */

type Assistant = Extract<AgentMessage, { role: 'assistant' }>
type Call = { fn: string; why: string; input: Row; details: Row; ms: number }

const THOUGHT =
  'The person wants a short, practical answer. I will read the file that decides this, check who uses it, then run the tests before I say anything.'

const CALLS: Call[] = [
  {
    fn: 'coder::read-file',
    why: 'Read retry.ts',
    input: { path: 'src/webhooks/retry.ts' },
    details: {
      path: 'src/webhooks/retry.ts',
      content: 'const MAX_ATTEMPTS = 8\nconst BASE_MS = 2_000\n',
      is_utf8: true,
      lines_returned: 2,
      total_lines: 2,
      more_lines: false,
      size: 46,
    },
    ms: 700,
  },
  {
    fn: 'coder::search',
    why: 'Search for MAX_ATTEMPTS',
    input: { query: 'MAX_ATTEMPTS', path: 'src' },
    details: {
      content_matches: [
        {
          path: 'src/webhooks/retry.ts',
          line: 1,
          column: 7,
          text: 'const MAX_ATTEMPTS = 8',
          before: [],
          after: [],
        },
      ],
      path_matches: [],
      truncated: false,
    },
    ms: 600,
  },
  {
    fn: 'shell::exec',
    why: 'Run the retry tests',
    input: { command: 'npm test -- retry' },
    details: {
      exit_code: 0,
      stdout: 'Tests: 12 passed, 12 total\nTime: 3.9 s',
      stderr: '',
      duration_ms: 1_600,
      timed_out: false,
      stdout_truncated: false,
      stderr_truncated: false,
    },
    ms: 1_600,
  },
]

const ANSWER = [
  'Yes, that holds. I checked three things:',
  '',
  '- `MAX_ATTEMPTS` is **8** and only `retry.ts` reads it.',
  '- The wait doubles from two seconds and stops at fifteen minutes.',
  '- All 12 retry tests pass.',
  '',
  'Nothing else needs to change for this.',
].join('\n')

export class Turns {
  /** Live scripts; stopping one drops its token, and its next step returns. */
  private readonly running = new Map<string, symbol>()

  constructor(
    private readonly engine: FakeEngine,
    private readonly world: World,
    private readonly speed = 1,
  ) {}

  /* ── the conversation's record ─────────────────────────────────── */

  add(id: string, item: Omit<TranscriptItem, 'parent_id'>): void {
    const session = this.world.sessions.get(id)
    if (!session) return
    const parent_id = session.entries.at(-1)?.entry_id ?? null
    session.entries.push({ ...item, parent_id })
    session.meta.message_count = session.entries.length
    session.meta.updated_at = Date.now()
    this.engine.fire('session::on-message-added', {
      session_id: id,
      parent_id,
      ...item,
      timestamp: Date.now(),
    })
  }

  private update(
    id: string,
    entry_id: string,
    message: AgentMessage,
    n: number,
  ) {
    const entry = this.world.sessions
      .get(id)
      ?.entries.find((row) => row.entry_id === entry_id)
    if (!entry) return
    entry.message = message
    this.engine.fire('session::on-message-updated', {
      session_id: id,
      entry_id,
      message,
      revision: n,
      timestamp: Date.now(),
    })
  }

  status(id: string, status: SessionStatus, status_reason?: string): void {
    const session = this.world.sessions.get(id)
    if (!session || session.meta.status === status) return
    const previous_status = session.meta.status
    session.meta.status = status
    session.meta.status_reason = status_reason
    this.engine.fire('session::on-status-changed', {
      session_id: id,
      status,
      previous_status,
      ...(status_reason ? { status_reason } : {}),
      timestamp: Date.now(),
    })
  }

  /** The context meter's snapshot, as the harness writes it after a step. */
  snapshot(id: string): Row {
    const total = this.world.context.get(id) ?? 21_000
    const tools = 9_400
    const talk = Math.max(0, total - tools - 6_200)
    return {
      session_id: id,
      turn_id: this.world.turns.get(id)?.turn_id,
      total,
      usable: 190_000,
      free: 190_000 - total,
      timestamp: Date.now(),
      categories: {
        system_prompt: 4_200,
        skills: 2_000,
        tools,
        messages: {
          user: Math.round(talk * 0.08),
          assistant: Math.round(talk * 0.27),
          function_result: Math.round(talk * 0.62),
          custom: Math.round(talk * 0.03),
        },
      },
      autocompact: {
        enabled: true,
        threshold_tokens: 160_000,
        source: 'default',
      },
    }
  }

  private meter(id: string, grow: number): void {
    this.world.context.set(id, (this.world.context.get(id) ?? 21_000) + grow)
    this.engine.fire('state::on-changed', {
      type: 'state',
      event_type: 'state:updated',
      scope: 'harness_context',
      key: id,
      new_value: this.snapshot(id),
    })
  }

  /* ── sending ───────────────────────────────────────────────────── */

  send(id: string, content: ContentBlock[], key: string = newId('key')): Row {
    const entry_id = `e_idem_${key.replace(/[^A-Za-z0-9_-]/g, '_')}`
    const message = { role: 'user' as const, content, timestamp: Date.now() }
    const turn = this.world.turns.get(id)
    if (active(turn) && turn) {
      turn.queued.push({
        id: newId('queued'),
        session_id: id,
        entry_id,
        message,
        channel: 'direct',
        queued_at: Date.now(),
      })
      this.engine.fire('harness::on-message-queued', {
        session_id: id,
        entry_id,
        queued_at: Date.now(),
        timestamp: Date.now(),
      })
      return {
        session_id: id,
        turn_id: turn.turn_id,
        accepted: true,
        queued: true,
      }
    }
    this.add(id, { entry_id, message })
    return { session_id: id, turn_id: this.start(id), accepted: true }
  }

  /** Starts a scripted turn and says its id. */
  start(id: string): string {
    const turn_id = newId('turn')
    const queued = this.world.turns.get(id)?.queued ?? []
    this.world.turns.set(id, {
      turn_id,
      status: 'running',
      step: 1,
      pending_function_calls: [],
      children: [],
      queued,
    })
    this.status(id, 'working')
    this.engine.fire('harness::on-turn-started', {
      session_id: id,
      turn_id,
      timestamp: Date.now(),
    })
    void this.play(id)
    return turn_id
  }

  stop(id: string): boolean {
    const turn = this.world.turns.get(id)
    if (!turn || !active(turn)) return false
    this.running.delete(id)
    const session = this.world.sessions.get(id)
    for (const entry of session?.entries ?? []) {
      const message = entry.message
      if (message?.role === 'assistant' && message.streaming)
        this.update(
          id,
          entry.entry_id,
          { ...message, streaming: false, stop_reason: 'aborted' },
          99_999,
        )
    }
    for (const call of this.openCalls(id)) this.result(id, call, null)
    this.end(id, 'cancelled')
    return true
  }

  /** Calls of a conversation without a result yet. */
  private openCalls(id: string): { id: string; fn: string }[] {
    const entries = this.world.sessions.get(id)?.entries ?? []
    const answered = new Set(
      entries.flatMap(({ message }) =>
        message?.role === 'function_result' ? [message.function_call_id] : [],
      ),
    )
    return entries.flatMap(({ message }) =>
      message?.role === 'assistant'
        ? message.content.flatMap((block) =>
            block.type === 'function_call' && !answered.has(block.id)
              ? [
                  {
                    id: block.id,
                    fn: String(
                      (block.arguments as Row | null)?.function ??
                        block.function_id,
                    ),
                  },
                ]
              : [],
          )
        : [],
    )
  }

  /** A call's result; `null` is a call that was stopped. */
  result(
    id: string,
    call: { id: string; fn: string },
    details: unknown,
    error = 'Stopped',
  ): void {
    const failed = details === null
    this.add(id, {
      entry_id: newId('e_result'),
      message: {
        role: 'function_result',
        function_call_id: call.id,
        function_id: call.fn,
        content: [
          { type: 'text', text: failed ? error : JSON.stringify(details) },
        ],
        details: failed ? { error } : details,
        is_error: failed,
        timestamp: Date.now(),
      },
    })
  }

  end(id: string, status: 'completed' | 'cancelled'): void {
    const turn = this.world.turns.get(id)
    if (!turn) return
    turn.status = status
    turn.pending_function_calls = []
    this.status(id, status === 'completed' ? 'done' : 'idle')
    this.engine.fire('harness::on-turn-completed', {
      session_id: id,
      turn_id: turn.turn_id,
      status,
      terminal: true,
      timestamp: Date.now(),
    })
    const next = turn.queued.shift()
    if (!next) return
    this.add(id, {
      entry_id: String(next.entry_id),
      message: next.message as AgentMessage,
    })
    this.start(id)
  }

  /** A held call was answered: it runs (or not), and the turn goes on. */
  async resume(id: string, allowed: boolean): Promise<void> {
    const turn = this.world.turns.get(id)
    if (!turn) return
    turn.status = 'running'
    turn.pending_function_calls = []
    for (const call of this.openCalls(id))
      this.result(
        id,
        call,
        allowed
          ? { exit_code: 0, stdout: 'Done in 2.1 s\n', stderr: '' }
          : null,
        'The person did not allow this call',
      )
    await this.play(id, allowed ? 'Done. It ran without errors.' : undefined)
  }

  /* ── the script ────────────────────────────────────────────────── */

  private async play(id: string, only?: string): Promise<void> {
    const token = Symbol(id)
    this.running.set(id, token)
    const alive = () => this.running.get(id) === token
    const wait = (ms: number) =>
      new Promise((resolve) => setTimeout(resolve, ms / this.speed))

    /** Streams one step; false once the turn was stopped. */
    const step = async (
      parts: { thinking?: string; text?: string; calls?: ContentBlock[] },
      done: Assistant['stop_reason'],
    ) => {
      const entry_id = newId('e_step')
      const key = String(
        this.world.sessions.get(id)?.meta.metadata?.model ?? '',
      )
      const [provider, model] = key.split('::')
      const message = (
        content: ContentBlock[],
        streaming: boolean,
      ): Assistant => ({
        role: 'assistant',
        content,
        stop_reason: done,
        streaming,
        model: model ?? 'claude-opus-5-5',
        provider: provider || 'anthropic',
        timestamp: Date.now(),
      })
      this.add(id, { entry_id, message: message([], true) })
      let revision = 1
      const written: ContentBlock[] = []
      for (const type of ['thinking', 'text'] as const) {
        const words = parts[type]?.match(/\S+\s*/g) ?? []
        for (let n = 3; n < words.length + 3; n += 3) {
          await wait(60)
          if (!alive()) return false
          const block = { type, text: words.slice(0, n).join('') }
          this.update(
            id,
            entry_id,
            message([...written, block], true),
            revision++,
          )
        }
        if (words.length > 0) written.push({ type, text: parts[type] ?? '' })
      }
      this.update(
        id,
        entry_id,
        message([...written, ...(parts.calls ?? [])], false),
        revision,
      )
      return true
    }

    await wait(500)
    if (!alive()) return
    if (only === undefined) {
      const [read, search, run] = CALLS.map((call) => ({
        ...call,
        id: newId('call'),
      }))
      for (const [thinking, text, calls] of [
        [THOUGHT, 'Let me check the code first.', [read, search]],
        [undefined, '', [run]],
      ] as const) {
        const streamed = await step(
          {
            thinking,
            text,
            calls: calls.map((call) => ({
              type: 'function_call',
              id: call.id,
              function_id: 'agent_call',
              arguments: {
                function: call.fn,
                description: call.why,
                payload: call.input,
              },
            })),
          },
          'function_call',
        )
        if (!streamed) return
        for (const call of calls) {
          await wait(call.ms)
          if (!alive()) return
          this.result(id, call, call.details)
        }
        this.meter(id, 2_600)
        const turn = this.world.turns.get(id)
        if (turn) turn.step += 1
      }
    }
    if (!(await step({ text: only ?? ANSWER }, 'end'))) return
    this.meter(id, 700)
    this.running.delete(id)
    this.end(id, 'completed')
  }
}
