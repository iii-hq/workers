/**
 * A settled `harness::ask` call whose card still waits on the person: the
 * collapsed row wears the waiting dot and says so, instead of a done check
 * and a duration that read as "answered". Server-rendered like
 * `renderer-row-summary.test.tsx` (`@/lib/ui-slots` mocked for the same
 * reason).
 */

import { renderToStaticMarkup } from 'react-dom/server'
import { describe, expect, it, vi } from 'vitest'
import type { FunctionCallMessage } from '@/types/chat'
import { FunctionCallCard } from './FunctionCallCard'

vi.mock('@/lib/ui-slots', () => ({
  useExtRenderers: () => [],
}))

const ASK_OUTPUT = {
  content: [{ type: 'text', text: 'Asked.' }],
  details: {
    status: 'awaiting_answer',
    question_id: 'q1',
    questions: [{ header: 'Start', question: 'Build this?', options: [] }],
  },
}

function ask(): FunctionCallMessage {
  return {
    id: 'm1',
    role: 'function-call',
    functionId: 'harness::ask',
    createdAt: 0,
    input: { questions: [] },
    output: ASK_OUTPUT,
    durationMs: 1200,
  }
}

function statusOf(html: string): string | undefined {
  return /class="activity-status-icon[^"]*" data-status="([a-z]+)"/.exec(
    html,
  )?.[1]
}

describe('a held call', () => {
  const held = (over: Partial<FunctionCallMessage> = {}) =>
    renderToStaticMarkup(
      <FunctionCallCard
        message={{
          id: 'm2',
          role: 'function-call',
          functionId: 'shell::run',
          createdAt: 0,
          input: { command: 'ls' },
          pendingApproval: true,
          functionCallId: 'fc-1',
          sessionId: 's',
          ...over,
        }}
        onApprove={() => {}}
        onDeny={() => {}}
        onAlwaysAllow={() => {}}
      />,
    )

  it('offers "approve always", but not for a function in "Always ask" (D-193)', () => {
    expect(held()).toContain('data-message-action="always-allow"')
    const asked = held({ asksEveryTime: true })
    expect(asked).toContain('data-message-action="approve"')
    expect(asked).toContain('data-message-action="deny"')
    expect(asked).not.toContain('always')
  })

  it("says what it does in the gate's words, with the JSON one press away", () => {
    const read: Partial<FunctionCallMessage> = {
      functionId: 'session::messages-tail',
      input: { session_id: 'revisor-logs-a195705', limit: 30 },
    }
    const words = 'Read the conversation “Revisor de logs”'
    expect(held(read)).toContain('revisor-logs-a195705')
    const said = held({ ...read, asks: { words, cut: false } })
    expect(said).toContain(words)
    expect(said).toContain('See the whole call')
    expect(said).not.toContain('revisor-logs-a195705')
    // Words that leave something out come with the call.
    const cut = held({ ...read, asks: { words, cut: true } })
    expect(cut).toContain(words)
    expect(cut).toContain('revisor-logs-a195705')
    // Of a function the gate knows nothing of, its words are the call again.
    const call = 'Call session::messages-tail with `{"limit":30}`'
    const unknown = held({ ...read, asks: { words: call, cut: false } })
    expect(unknown).toContain('revisor-logs-a195705')
    expect(unknown).not.toContain(call)
  })
})

describe('a question card that waits on the person', () => {
  it('shows the waiting dot and says so on its row', () => {
    const html = renderToStaticMarkup(
      <FunctionCallCard message={ask()} waitingOnPerson />,
    )
    expect(statusOf(html)).toBe('pending')
    expect(html).toContain('1 question · waiting for you')
    expect(html).not.toContain('1.2s')
  })

  it('reads as done once it is answered', () => {
    const html = renderToStaticMarkup(<FunctionCallCard message={ask()} />)
    expect(statusOf(html)).toBe('done')
    expect(html).toContain('1 question · 1.2s')
  })
})
