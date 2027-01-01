import type {
  ContentBlock,
  SessionMeta,
  TranscriptItem,
} from '@/lib/sessions/types'

/** What the fake engine knows: plain data, which the functions read and write. */

export const SECOND = 1_000
export const MINUTE = 60 * SECOND
export const HOUR = 60 * MINUTE
export const DAY = 24 * HOUR

export type Row = Record<string, unknown>

export interface Session {
  meta: SessionMeta
  entries: TranscriptItem[]
}

export interface Turn {
  turn_id: string
  status: 'running' | 'awaiting_functions' | 'completed' | 'cancelled'
  step: number
  pending_function_calls: string[]
  children: Row[]
  queued: Row[]
}

export interface Attachment {
  attachment_id: string
  session_id: string
  name: string
  mime: string
  size: number
  sha256: string
  created_at: number
  data: string
}

export interface World {
  now: number
  sessions: Map<string, Session>
  /** The last turn of a conversation, running or not. */
  turns: Map<string, Turn>
  /** A conversation's checklist (`harness::todo`). */
  todos: Map<string, Row>
  /** Context meter of a conversation: tokens in use. */
  context: Map<string, number>
  projects: Row[]
  projectsRevision: number
  folders: Row[]
  harnesses: Row[]
  providers: Row[]
  models: Row[]
  /** Models by harness, for a harness with its own list. */
  harnessModels: Record<string, { providers: Row[]; models: Row[] }>
  workers: string[]
  /** `tmux::usage::read` → `claude`. */
  claude: Row
  approvals: Row[]
  /** `harness::ask` entries, open or settled. */
  asks: Row[]
  observers: Map<string, Row[]>
  /** Background work by conversation. */
  background: Map<string, { items: Row[]; output: Record<string, string> }>
  /** Folders a conversation may write to beside its own. */
  grants: Map<string, string[]>
  /** What `harness::context-items` adds to what the conversations tell. */
  contextItems: Map<string, Row>
  attachments: Map<string, Attachment>
  /** Changed files by folder: `[code, path, added, removed]`. */
  changes: Map<string, [string, string, number, number][]>
  branches: Map<string, string>
  pullRequests: Row[]
  tickets: Row[]
  approvalMode: string
  alwaysAllow: Row[]
  /** What an “always” let through: the gate's, the limits' and Claude Code's. */
  standing: { gate: Row[]; limits: string[]; claude: Row[] }
  /** Claude Code sessions open in terminals. */
  terminals: Row[]
  /** The engine's own `state`, by `scope/key`. */
  state: Map<string, unknown>
  agentOptions: Map<string, Row>
  chatSettings: Row
  workspace: Row
}

let nextId = 1
export const newId = (prefix: string) =>
  `${prefix}_${(nextId++).toString(36).padStart(4, '0')}`

/** Writes a conversation's entries in order, one every few seconds. */
export class Transcript {
  readonly entries: TranscriptItem[] = []
  private at: number

  constructor(
    private readonly id: string,
    start: number,
    private readonly model = 'claude-opus-5-5',
    private readonly provider = 'anthropic',
    private readonly pace = 9 * SECOND,
  ) {
    this.at = start
  }

  get last(): string | null {
    return this.entries.at(-1)?.entry_id ?? null
  }

  get time(): number {
    return this.at
  }

  private push(item: Omit<TranscriptItem, 'entry_id' | 'parent_id'>): string {
    const entry_id = `${this.id}-${this.entries.length + 1}`
    this.entries.push({ entry_id, parent_id: this.last, ...item })
    this.at += this.pace
    return entry_id
  }

  wait(ms: number): this {
    this.at += ms
    return this
  }

  user(text: string, blocks: ContentBlock[] = []): this {
    this.push({
      message: {
        role: 'user',
        content: [...blocks, { type: 'text', text }],
        timestamp: this.at,
      },
    })
    return this
  }

  /** A step of the agent: what it thought, wrote and called. */
  agent(
    text: string,
    options: {
      thinking?: string
      calls?: ContentBlock[]
      blocks?: ContentBlock[]
      origin?: Row
    } = {},
  ): this {
    const { thinking, calls = [], blocks = [], origin } = options
    this.push({
      message: {
        role: 'assistant',
        content: [
          ...(thinking ? [{ type: 'thinking' as const, text: thinking }] : []),
          ...(text ? [{ type: 'text' as const, text }] : []),
          ...blocks,
          ...calls,
        ],
        stop_reason: calls.length > 0 ? 'function_call' : 'end',
        model: this.model,
        provider: this.provider,
        timestamp: this.at,
      },
      ...(origin ? { origin } : {}),
    })
    return this
  }

  /** Calls and their results. A call without `details` is still running. */
  calls(
    rows: {
      id?: string
      fn: string
      why?: string
      input: Row
      text?: string
      details?: unknown
      error?: string
      tookMs?: number
    }[],
    text = '',
    thinking?: string,
  ): this {
    const made = rows.map((row, i) => ({
      ...row,
      id: row.id ?? `${this.id}-call-${this.entries.length + 1}-${i + 1}`,
    }))
    this.agent(text, {
      thinking,
      calls: made.map((row) => ({
        type: 'function_call' as const,
        id: row.id,
        function_id: 'agent_call',
        arguments: {
          function: row.fn,
          ...(row.why ? { description: row.why } : {}),
          payload: row.input,
        },
      })),
    })
    for (const row of made) {
      if (row.details === undefined && row.error === undefined) continue
      this.at += (row.tookMs ?? 900) - this.pace
      this.push({
        message: {
          role: 'function_result',
          function_call_id: row.id,
          function_id: row.fn,
          content: [
            {
              type: 'text',
              text: row.error ?? row.text ?? JSON.stringify(row.details),
            },
          ],
          details: row.details ?? { error: row.error },
          is_error: row.error !== undefined,
          timestamp: this.at,
        },
      })
    }
    return this
  }

  custom(custom_type: string, data: Row): this {
    this.push({ custom: { custom_type, data } })
    return this
  }
}

/** A conversation's record, `ago` being its last activity. */
export function session(
  world: World,
  id: string,
  title: string,
  ago: number,
  options: Partial<Omit<SessionMeta, 'session_id' | 'title'>> & {
    entries?: TranscriptItem[]
  } = {},
): Session {
  const { entries = [], metadata, ...meta } = options
  const updated_at = world.now - ago
  const made: Session = {
    meta: {
      session_id: id,
      title,
      description: '',
      status: 'idle',
      kind: 'user',
      harness: 'iii',
      created_at: updated_at - 40 * MINUTE,
      updated_at,
      message_count: entries.length,
      ...meta,
      metadata: { surface: 'console', ...metadata },
    },
    entries,
  }
  world.sessions.set(id, made)
  return made
}

export function turn(world: World, id: string, patch: Partial<Turn> = {}) {
  const made: Turn = {
    turn_id: newId('turn'),
    status: 'running',
    step: 4,
    pending_function_calls: [],
    children: [],
    queued: [],
    ...patch,
  }
  world.turns.set(id, made)
  return made
}

export const active = (found: Turn | undefined) =>
  found?.status === 'running' || found?.status === 'awaiting_functions'
