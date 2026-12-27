import { describe, expect, it, vi } from 'vitest'
import type { Message } from '@/types/chat'
import {
  HANDOFF_SYSTEM_PROMPT,
  handoffMessage,
  handoffTranscript,
  summarizeForHandoff,
} from './chat-handoff'

const transcript: Message[] = [
  {
    id: 'm0',
    role: 'system',
    createdAt: 0,
    kind: 'compaction',
    content: 'compacted',
    summaryText: 'They set up the repo.',
  },
  {
    id: 'm1',
    role: 'user',
    createdAt: 1,
    content: 'Add a /health route',
    attachments: [{ id: 'a', name: 'spec.md', size: 3, type: 'text/markdown' }],
  },
  {
    id: 'm2',
    role: 'function-call',
    createdAt: 2,
    functionId: 'coder::write',
    input: { path: 'src/health.ts' },
  } as Message,
  { id: 'm3', role: 'thought', createdAt: 3, content: 'hidden' } as Message,
  {
    id: 'm4',
    role: 'assistant',
    createdAt: 4,
    content: 'Added src/health.ts.',
  } as Message,
]

describe('handoffTranscript', () => {
  it('keeps the words, the calls and earlier summaries, not thoughts', () => {
    const text = handoffTranscript(transcript)
    expect(text).toContain(
      'Summary of the earlier part of the conversation:\nThey set up the repo.',
    )
    expect(text).toContain('Person: Add a /health route\n(attached: spec.md)')
    expect(text).toContain('Agent called coder::write {"path":"src/health.ts"}')
    expect(text).toContain('Agent: Added src/health.ts.')
    expect(text).not.toContain('hidden')
  })

  // Prevents: a handover that brings back what /clear put away.
  it('tells nothing from before a fresh session', () => {
    const text = handoffTranscript([
      ...transcript,
      {
        id: 'line',
        role: 'system',
        kind: 'compaction',
        cleared: true,
        content: 'New session',
        createdAt: 9,
      },
      { id: 'u9', role: 'user', content: 'Start over.', createdAt: 10 },
    ])
    expect(text).toBe('Person: Start over.')
  })

  it('keeps the newest part of a long chat', () => {
    const long = Array.from(
      { length: 400 },
      (_, i): Message => ({
        id: `u${i}`,
        role: 'user',
        createdAt: i,
        content: `${i} ${'x'.repeat(300)}`,
      }),
    )
    const text = handoffTranscript(long)
    expect(text.length).toBeLessThan(61_000)
    expect(text.startsWith('…')).toBe(true)
    expect(text).toContain('399 ')
  })
})

describe('summarizeForHandoff', () => {
  it('asks the chat model for the summary', async () => {
    const call = vi.fn().mockResolvedValue({
      message: { content: [{ type: 'text', text: '## Goal\nA health route' }] },
    })
    const summary = await summarizeForHandoff(
      { call },
      {
        sessionId: 's1',
        model: 'anthropic/claude-sonnet-5-5',
        messages: transcript,
      },
    )
    expect(summary).toBe('## Goal\nA health route')
    const [fn, payload] = call.mock.calls[0]
    expect(fn).toBe('router::complete')
    expect(payload.system_prompt).toBe(HANDOFF_SYSTEM_PROMPT)
    expect(payload.messages[0].content[0].text).toContain('Person: Add a')
  })

  it('says why it could not write one', async () => {
    const call = vi.fn().mockResolvedValue({
      message: { stop_reason: 'error', error_message: 'rate limited' },
    })
    await expect(
      summarizeForHandoff(
        { call },
        { sessionId: 's1', model: 'm', messages: transcript },
      ),
    ).rejects.toThrow('The summary could not be written: rate limited')
    await expect(
      summarizeForHandoff(
        { call },
        { sessionId: 's1', model: null, messages: transcript },
      ),
    ).rejects.toThrow('no model')
  })
})

describe('handoffMessage', () => {
  const from = { title: 'Fix the login bug', sessionId: 'sess-1' }

  it('names the earlier chat and how to read it, then asks to carry on', () => {
    expect(handoffMessage('  S  ', from)).toBe(
      [
        'Continuing from an earlier chat "Fix the login bug". Here is a summary of it:',
        'S',
        'If you need more than this summary, read that chat with session::messages {"session_id":"sess-1"}. Carry on from where it left off.',
      ].join('\n\n'),
    )
  })

  // Prevents: the new agent sent to read what /clear put away.
  it('leaves out what stands above a fresh session', () => {
    expect(handoffMessage('S', { ...from, cleared: true })).toContain(
      '{"session_id":"sess-1"}, but only from its last compaction entry with `cleared: true` on',
    )
  })

  it('turns headings into label lines and folds blank runs', () => {
    expect(
      handoffMessage('## Goal\n\n\n\n- a\n### Next steps:\n- b', from),
    ).toContain(
      'summary of it:\n\nGoal:\n\n- a\nNext steps:\n- b\n\nIf you need',
    )
  })

  it('leaves the name out when the chat has no title', () => {
    expect(handoffMessage('S', { title: '  ', sessionId: 'sess-1' })).toMatch(
      /^Continuing from an earlier chat\. Here is a summary of it:/,
    )
  })

  it('ends on the ask, not on blank room for the person to type', () => {
    expect(handoffMessage('S', from)).not.toMatch(/\s$/)
  })
})
