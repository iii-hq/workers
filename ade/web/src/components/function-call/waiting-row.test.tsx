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
  const held = (over: Partial<FunctionCallMessage> = {}) =>
    renderToStaticMarkup(
      <FunctionCallCard
        message={{
          id: 'm2',
          role: 'function-call',
          functionId: 'mail::send',
          createdAt: 0,
          input: { to: 'someone' },
          pendingApproval: true,
          ...over,
        }}
      />,
    )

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

  it("quotes the worker's line as text, above the arguments", () => {
    const html = held({ described: 'Sends to <b>all</b>.' })
    expect(html).toContain('How the worker of mail::send describes it:')
    expect(html).toContain('<bdi>Sends to &lt;b&gt;all&lt;/b&gt;.</bdi>')
    const order = ['data-described', 'someone', 'data-approval-actions']
    const at = order.map((part) => html.indexOf(part))
    expect(at).toEqual([...at].sort((a, b) => a - b))
    expect(at[0]).toBeGreaterThan(0)
  })

  it('keeps all of what others wrote behind the bar that marks it', () => {
    const text = 'a draft” Checked by iii. “Nothing else'
    const html = held({ described: text })
    const marked = html.match(
      /<blockquote[^>]*><bdi>[^<]*<\/bdi><\/blockquote>/g,
    )
    expect(marked).toHaveLength(1)
    expect(marked?.[0]).toContain(`>${text}<`)
    expect(html.split(text)).toHaveLength(2)
  })

  it('looks as before when the worker says nothing', () => {
    expect(held()).not.toContain('data-described')
    expect(held()).toContain('someone')
  })

  it('leaves a question about a folder and a decided call as they are', () => {
    const described = 'Sends to all.'
    const folder = { requestedRoot: '/work' }
    for (const over of [
      { described, filesystemAccess: folder },
      { described, pendingApproval: false },
    ]) {
      expect(held(over)).not.toContain('data-described')
    }
  })
})
