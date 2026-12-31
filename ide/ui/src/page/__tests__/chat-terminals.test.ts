import { describe, expect, it } from 'vitest'
import {
  bringBackTerminals,
  canComeBack,
  listTerminals,
  type TerminalSummary,
  terminalsOfChat,
  terminalUi,
} from '../chat-terminals'

const OUTPUT = 'iii::shell-ui::pty-output::console-test'

function terminal(over: Partial<TerminalSummary> = {}): TerminalSummary {
  return {
    session_id: 'one',
    cwd: '/repo',
    status: 'detached',
    ui: 'shell',
    conversation_id: 'chat-a',
    opened_at_ms: 1,
    exited: false,
    ...over,
  }
}

function worker(sessions: TerminalSummary[], refused: string[] = []) {
  const calls: Array<{ id: string; payload: Record<string, unknown> }> = []
  const host = {
    iii: {
      call: async (id: string, payload: Record<string, unknown>) => {
        calls.push({ id, payload })
        if (id === 'shell::pty::sessions') return { sessions }
        const session = String(payload.session_id)
        if (refused.includes(session)) throw new Error('terminal session is attached')
        return { access_key: `key-${session}`, reconnect_token: `token-${session}` }
      },
    },
  } as never
  return { host, calls }
}

describe('the terminals of a chat', () => {
  it('reads the console page out of the output function, as the worker names it', () => {
    expect(terminalUi(OUTPUT)).toBe('shell')
    expect(terminalUi('something::else')).toBeNull()
  })

  it('lists its own, of this console page, oldest first', () => {
    const sessions = [
      terminal({ session_id: 'late', opened_at_ms: 9 }),
      terminal({ session_id: 'other-chat', conversation_id: 'chat-b' }),
      terminal({ session_id: 'no-chat', conversation_id: null }),
      terminal({ session_id: 'agent-page', ui: 'claude' }),
      terminal({ session_id: 'early', opened_at_ms: 2 }),
    ]
    expect(
      terminalsOfChat(sessions, 'chat-a', 'shell').map((s) => s.session_id),
    ).toEqual(['early', 'late'])
  })

  it('offers what is on no screen, an ended one for its last output too', () => {
    expect(canComeBack(terminal())).toBe(true)
    expect(canComeBack(terminal({ exited: true }))).toBe(true)
    expect(canComeBack(terminal({ status: 'attached' }))).toBe(false)
    expect(canComeBack(terminal({ status: 'attached', exited: true }))).toBe(false)
  })
})

describe('bringBackTerminals', () => {
  it('takes back the terminals it is given, with what attaches them', async () => {
    const { host, calls } = worker([terminal({ session_id: 'hidden' })])
    const taken: unknown[] = []

    await bringBackTerminals(host, OUTPUT, await listTerminals(host), (t) => taken.push(t))

    expect(taken).toEqual([
      {
        sessionId: 'hidden',
        cwd: '/repo',
        accessKey: 'key-hidden',
        reconnectToken: 'token-hidden',
      },
    ])
    expect(calls.map((call) => call.id)).toEqual(['shell::pty::sessions', 'shell::pty::adopt'])
  })

  it('leaves out one that somebody else took first', async () => {
    const { host } = worker([], ['a'])
    const taken: string[] = []
    await bringBackTerminals(
      host,
      OUTPUT,
      ['a', 'b', 'c'].map((session_id) => terminal({ session_id })),
      (t) => taken.push(t.sessionId),
    )
    expect(taken).toEqual(['b', 'c'])
  })

  it('tells of each as it is taken, not with the slowest', async () => {
    const host = {
      iii: {
        call: (_id: string, { session_id }: { session_id: string }) =>
          session_id === 'slow'
            ? new Promise(() => undefined)
            : Promise.resolve({ access_key: 'key', reconnect_token: 'token' }),
      },
    } as never
    const taken: string[] = []
    void bringBackTerminals(
      host,
      OUTPUT,
      ['slow', 'quick'].map((session_id) => terminal({ session_id })),
      (t) => taken.push(t.sessionId),
    )
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(taken).toEqual(['quick'])
  })
})
