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

describe('a call that waits for approval', () => {
  it('offers no "always" where none would count', () => {
    const card = (eachTime?: boolean) =>
      renderToStaticMarkup(
        <FunctionCallCard
          message={{
            id: 'm3',
            role: 'function-call',
            functionId: 'mail::wipe',
            createdAt: 0,
            input: {},
            pendingApproval: true,
            eachTime,
          }}
          onAlwaysAllow={() => {}}
        />,
      )
    const always = /always/i
    expect(card()).toMatch(always)
    expect(card(true)).not.toMatch(always)
    expect(card(true)).toContain('data-message-action="deny"')
  })
})
