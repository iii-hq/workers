/**
 * A made-up engine for the workspaces stress page: it stores the layout, one
 * chat, one trace and a few workers, and counts what the console asks for.
 * Every answer takes `ANSWER_MS`, so a page that starts over shows its loading
 * state the way it does on a real engine. Functions it doesn't know answer
 * `function_not_found`, as an engine without that worker does.
 */

import {
  generateStressTrace,
  summarizeStressTrace,
} from '@iii-dev/traces-ui/src/fixtures/stress-traces'
import type { ISdk } from 'iii-browser-sdk'
import type { SessionMeta, TranscriptItem } from '@/lib/sessions/types'

const ANSWER_MS = 20
const STARTED_AT = 1_736_500_000_000
export const STRESS_SESSION_ID = 'stress-session'

type CallArgs = { function_id: string; payload?: Record<string, unknown> }
type Handler = (data: unknown) => Promise<unknown>

export interface WorkspacesSdk {
  sdk: ISdk
  /** Calls so far, by function id. */
  calls: Record<string, number>
  /** Observers held right now, by the function they observe. */
  observers: () => Record<string, number>
  /** Grow the chat's last reply, as a streaming model does. */
  stream: (text: string) => Promise<void>
}

function transcript(messages: number): TranscriptItem[] {
  return Array.from({ length: messages }, (_, index): TranscriptItem => {
    const timestamp = STARTED_AT + index * 1_000
    const content = [
      {
        type: 'text' as const,
        text: `Message ${index}. ${'A line long enough to wrap and to scroll. '.repeat(8)}`,
      },
    ]
    return {
      entry_id: `entry-${index}`,
      parent_id: index === 0 ? null : `entry-${index - 1}`,
      message:
        index % 2 === 0
          ? { role: 'user', content, timestamp }
          : {
              role: 'assistant',
              content,
              stop_reason: 'end',
              model: 'stress-model',
              provider: 'stress',
              timestamp,
            },
    }
  })
}

export function createWorkspacesSdk(
  layout: Record<string, unknown>,
): WorkspacesSdk {
  const calls: Record<string, number> = {}
  const handlers = new Map<string, Handler>()
  const observed = new Map<string, { source: string; target: string }>()
  const spans = generateStressTrace({ spanCount: 200 })
  const items = transcript(40)
  const session: SessionMeta = {
    session_id: STRESS_SESSION_ID,
    title: 'A chat to come back to',
    description: '',
    status: 'done',
    kind: 'user',
    created_at: STARTED_AT,
    updated_at: STARTED_AT,
    message_count: items.length,
  }
  const workers = ['session-manager', 'harness', 'state', 'cron'].map(
    (name) => ({ id: name, name, status: 'connected', functions: [] }),
  )
  let stored: Record<string, unknown> = { ...layout, revision: 1 }
  let observerId = 0
  let revision = 0

  function answer(id: string, payload: Record<string, unknown>): unknown {
    switch (id) {
      case 'ade::workspace::get':
        return { value: stored }
      case 'ade::workspace::set':
        stored = {
          ...(payload.value as Record<string, unknown>),
          revision: Number(stored.revision) + 1,
        }
        return { value: stored }
      case 'ade::ui-manifest':
        return { disabled: true }
      case 'configuration::get':
        return { value: {} }
      case 'engine::workers::list':
        return { workers }
      case 'compose::status':
        return {
          containers: workers.map(({ name }) => ({
            container: name,
            state: 'ready',
            owned: true,
          })),
        }
      case 'engine::functions::list':
        return { functions: [] }
      case 'engine::traces::list':
        return {
          traces: [summarizeStressTrace(spans)],
          total: 1,
          offset: 0,
          limit: 100,
        }
      case 'engine::traces::spans':
        return { spans, total: spans.length, offset: 0, limit: 10_000 }
      case 'engine::traces::group_by':
        return { groups: [] }
      case 'engine::logs::list':
        return { logs: [], total: 0 }
      case 'session::list':
        return { sessions: [session], next_cursor: null }
      case 'session::get':
        return session
      case 'session::messages-tail':
        return {
          messages: items,
          has_more: false,
          oldest_entry_id: items[0].entry_id,
        }
      case 'stress::rows':
        return { rows: 400 }
      default:
        throw Object.assign(new Error(`Function ${id} not found`), {
          code: 'function_not_found',
        })
    }
  }

  async function emit(source: string, event: unknown): Promise<void> {
    const targets = [...observed]
      .filter(([, observer]) => observer.source === source)
      .map(([id, { target }]) =>
        handlers.get(target)?.({
          observer_id: id,
          status: 'ok',
          input: event,
          output: event,
        }),
      )
    await Promise.allSettled(targets)
  }

  const sdk = {
    async call({ function_id, payload }: CallArgs) {
      calls[function_id] = (calls[function_id] ?? 0) + 1
      await new Promise((resolve) => setTimeout(resolve, ANSWER_MS))
      return answer(function_id, payload ?? {})
    },
    registerFunction(id: string, handler: Handler) {
      handlers.set(id, handler)
      return { unregister: () => handlers.delete(id) }
    },
    observe(source: { function_id: string }, target: string) {
      const id = `observer-${++observerId}`
      observed.set(id, { source: source.function_id, target })
      return { id, dispose: async () => void observed.delete(id) }
    },
    addConnectionStateListener(listener: (state: string) => void) {
      listener('connected')
      return () => {}
    },
    shutdown: async () => {},
  } as unknown as ISdk

  return {
    sdk,
    calls,
    observers() {
      const held: Record<string, number> = {}
      for (const { source } of observed.values())
        held[source] = (held[source] ?? 0) + 1
      return held
    },
    async stream(text) {
      const last = items[items.length - 1]
      if (last.message?.role !== 'assistant') return
      last.message = {
        ...last.message,
        content: [{ type: 'text', text }],
      }
      await emit('session::on-message-updated', {
        session_id: STRESS_SESSION_ID,
        entry_id: last.entry_id,
        message: last.message,
        revision: ++revision,
        timestamp: Date.now(),
      })
    },
  }
}
