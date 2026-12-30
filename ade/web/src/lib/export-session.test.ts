import { beforeEach, describe, expect, it, vi } from 'vitest'

const mockCall = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mockCall }),
}))

import type {
  AssistantMessage,
  Conversation,
  FunctionCallMessage,
  Message,
  SystemMessage,
  ThoughtMessage,
  UserMessage,
} from '@/types/chat'
import {
  buildExportFilename,
  conversationForExport,
  conversationToMarkdown,
  formatTimestamp,
  messagesToMarkdown,
} from './export-session'

function baseConversation(messages: Message[] = []): Conversation {
  return {
    id: 'conv-12345678-abcd',
    title: 'Test session',
    model: 'openai::gpt-5',
    messages,
    createdAt: Date.UTC(2025, 0, 1, 12, 0, 0),
    updatedAt: Date.UTC(2025, 0, 1, 12, 30, 0),
  }
}

describe('conversationToMarkdown', () => {
  it('renders a header for an empty conversation with no-messages marker', () => {
    const out = conversationToMarkdown(baseConversation())
    expect(out).toMatch(/^# Session: Test session/)
    expect(out).toContain('- ID: `conv-12345678-abcd`')
    expect(out).toContain('- Model: `openai::gpt-5`')
    expect(out).toContain('- Message count: 0')
    expect(out).toContain('_(no messages)_')
  })

  it('renders one of each message type with correct headings', () => {
    const user: UserMessage = {
      id: 'u1',
      role: 'user',
      content: 'hello',
      createdAt: 1,
    }
    const assistant: AssistantMessage = {
      id: 'a1',
      role: 'assistant',
      content: 'world',
      model: 'openai::gpt-5',
      createdAt: 2,
    }
    const thought: ThoughtMessage = {
      id: 't1',
      role: 'thought',
      content: 'thinking…',
      durationMs: 100,
      createdAt: 3,
    }
    const fcallNoOutput: FunctionCallMessage = {
      id: 'f1',
      role: 'function-call',
      functionId: 'search',
      input: { query: 'foo' },
      createdAt: 4,
    }
    const fcallWithOutput: FunctionCallMessage = {
      id: 'f2',
      role: 'function-call',
      functionId: 'search',
      input: { query: 'bar' },
      output: { hits: 3 },
      createdAt: 5,
    }
    const sys: SystemMessage = {
      id: 's1',
      role: 'system',
      content: 'compacted',
      tone: 'info',
      kind: 'compaction',
      createdAt: 6,
    }

    const out = conversationToMarkdown(
      baseConversation([
        user,
        assistant,
        thought,
        fcallNoOutput,
        fcallWithOutput,
        sys,
      ]),
    )

    expect(out).toContain('## User\nhello')
    expect(out).toContain('## Assistant (openai::gpt-5)\nworld')
    expect(out).toContain('## Thought\nthinking…')
    expect(out).toContain('## Call — search')
    expect(out).toContain('"query": "foo"')
    expect(out).toContain('"query": "bar"')
    expect(out).toContain('"hits": 3')
    expect(out).toContain('## System — info (compaction)\ncompacted')
  })

  it('omits the Output block when output is undefined', () => {
    const fcall: FunctionCallMessage = {
      id: 'f1',
      role: 'function-call',
      functionId: 'search',
      input: { q: 'x' },
      createdAt: 1,
    }
    const out = conversationToMarkdown(baseConversation([fcall]))
    expect(out).toContain('**Input:**')
    expect(out).not.toContain('**Output:**')
  })

  it('lists attachments by metadata without leaking dataUrl base64', () => {
    const user: UserMessage = {
      id: 'u1',
      role: 'user',
      content: 'see image',
      createdAt: 1,
      attachments: [
        {
          id: 'att1',
          name: 'screenshot.png',
          size: 2048,
          type: 'image/png',
          dataUrl: 'data:image/png;base64,AAAABBBBCCCCDDDD',
        },
      ],
    }
    const out = conversationToMarkdown(baseConversation([user]))
    expect(out).toContain(
      '**Attachments:** `screenshot.png` (image/png, 2.0 KB)',
    )
    expect(out).not.toContain('AAAABBBBCCCCDDDD')
    expect(out).not.toContain('data:image/png')
  })

  /* A chip hydrated from a `file` block lists like any other: name, type and
     size. The store id is a console-internal handle, not transcript content. */
  it('lists a stored-file chip by metadata without its attachment id', () => {
    const user: UserMessage = {
      id: 'u2',
      role: 'user',
      content: 'read this',
      createdAt: 1,
      attachments: [
        {
          id: 'a_1',
          name: 'report.pdf',
          size: 12345,
          type: 'application/pdf',
          attachmentId: 'a_1',
        },
      ],
    }
    const out = conversationToMarkdown(baseConversation([user]))
    expect(out).toContain(
      '**Attachments:** `report.pdf` (application/pdf, 12.1 KB)',
    )
    expect(out).not.toContain('a_1')
  })

  it('falls back to String(value) for non-serialisable function call input', () => {
    const circular: { self?: unknown } = {}
    circular.self = circular
    const fcall: FunctionCallMessage = {
      id: 'f1',
      role: 'function-call',
      functionId: 'broken',
      input: circular,
      createdAt: 1,
    }
    const out = conversationToMarkdown(baseConversation([fcall]))
    expect(out).toContain('## Call — broken')
    // Either '[object Object]' from the toString fallback or the markdown
    // simply didn't throw — both signal graceful handling.
    expect(out).toContain('[object Object]')
  })

  it('preserves message order', () => {
    const m1: UserMessage = {
      id: 'u1',
      role: 'user',
      content: 'first',
      createdAt: 1,
    }
    const m2: AssistantMessage = {
      id: 'a1',
      role: 'assistant',
      content: 'second',
      createdAt: 2,
    }
    const m3: UserMessage = {
      id: 'u2',
      role: 'user',
      content: 'third',
      createdAt: 3,
    }
    const out = conversationToMarkdown(baseConversation([m1, m2, m3]))
    const firstIdx = out.indexOf('first')
    const secondIdx = out.indexOf('second')
    const thirdIdx = out.indexOf('third')
    expect(firstIdx).toBeGreaterThan(-1)
    expect(secondIdx).toBeGreaterThan(firstIdx)
    expect(thirdIdx).toBeGreaterThan(secondIdx)
  })

  it('annotates a pending-approval call in the heading', () => {
    const fcall: FunctionCallMessage = {
      id: 'f1',
      role: 'function-call',
      functionId: 'delete_file',
      input: { path: '/tmp/x' },
      pendingApproval: true,
      createdAt: 1,
    }
    const out = conversationToMarkdown(baseConversation([fcall]))
    expect(out).toContain('## Call — delete_file (pending approval)')
  })
})

describe('buildExportFilename', () => {
  it('uses the first 8 chars of the conversation id', () => {
    const filename = buildExportFilename(baseConversation())
    expect(filename).toMatch(/^iii-session-conv-123-\d{8}-\d{4}\.md$/)
  })

  it('falls back to `session` when the id is empty', () => {
    const conv = { ...baseConversation(), id: '' }
    const filename = buildExportFilename(conv)
    expect(filename).toMatch(/^iii-session-session-\d{8}-\d{4}\.md$/)
  })
})

describe('buildExportFilename with suffix', () => {
  it('inserts the suffix between id and timestamp', () => {
    const filename = buildExportFilename(baseConversation(), 'full')
    expect(filename).toMatch(/^iii-session-conv-123-full-\d{8}-\d{4}\.md$/)
  })
})

describe('conversationToMarkdown header', () => {
  it('counts the sub-agents only in an export that has them', () => {
    expect(conversationToMarkdown(baseConversation(), 2)).toContain(
      '- Sub-agents: 2',
    )
    expect(conversationToMarkdown(baseConversation())).not.toContain(
      'Sub-agents',
    )
  })

  it('leaves out a model the chat does not have', () => {
    const chat = { ...baseConversation(), model: null }
    expect(conversationToMarkdown(chat)).not.toContain('Model')
  })

  it('names the pictures of a reply, without a size that is not known', () => {
    const picture = { id: 'p', name: 'chart.png', size: 0, type: 'image/png' }
    const out = messagesToMarkdown([
      {
        id: 'a',
        role: 'assistant',
        content: '',
        createdAt: 1,
        pictures: [picture],
      },
    ])
    expect(out).toContain('`chart.png` (image/png)')
    expect(out).not.toContain('_(empty)_')
  })
})

describe('messagesToMarkdown', () => {
  it('renders messages identically to the conversation body', () => {
    const user: UserMessage = {
      id: 'u1',
      role: 'user',
      content: 'hello',
      createdAt: 1,
    }
    expect(messagesToMarkdown([user])).toBe('## User\nhello')
  })
})

describe('formatTimestamp', () => {
  it('renders ISO timestamps', () => {
    expect(formatTimestamp(Date.UTC(2025, 0, 1, 12, 0, 0))).toBe(
      '2025-01-01T12:00:00.000Z',
    )
  })
})

describe('conversationForExport', () => {
  beforeEach(() => {
    mockCall.mockReset()
  })

  const stored = {
    messages: [
      {
        entry_id: 'e1',
        message: {
          role: 'user',
          content: [{ type: 'text', text: 'the whole story' }],
          timestamp: 1,
        },
      },
    ],
  }

  it('reads the transcript of a chat that was listed but never opened', async () => {
    mockCall.mockResolvedValue(stored)
    const out = await conversationForExport({
      ...baseConversation(),
      hydrated: false,
    })
    expect(mockCall).toHaveBeenCalledWith(
      'session::messages',
      expect.objectContaining({
        session_id: 'conv-12345678-abcd',
        include_image_data: false,
      }),
      undefined,
    )
    expect(conversationToMarkdown(out)).toContain('the whole story')
  })

  it('uses a window that already holds everything as is', async () => {
    const whole = { ...baseConversation(), hydrated: true }
    expect(await conversationForExport(whole)).toBe(whole)
    expect(mockCall).not.toHaveBeenCalled()
  })

  it.each([
    ['never opened', { hydrated: false }],
    ['paged', { hydrated: true, history: { hasMore: true } }],
  ])('rejects rather than hand on a partial chat: %s', async (_, extra) => {
    mockCall.mockRejectedValue(new Error('engine offline'))
    await expect(
      conversationForExport({ ...baseConversation(), ...extra }),
    ).rejects.toThrow('engine offline')
  })
})
