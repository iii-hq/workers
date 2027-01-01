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
  conversationToMarkdown,
  exportAsMarkdown,
  fetchWorkerVersions,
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

describe('conversationToMarkdown — workers block', () => {
  it('renders sorted name: version bullets after the message count', () => {
    const out = conversationToMarkdown(baseConversation(), [
      { name: 'llm-router', version: '1.3.3' },
      { name: 'console', version: '1.7.2' },
      { name: 'harness', version: '1.5.2' },
    ])
    const idx = out.indexOf('- Workers:')
    expect(idx).toBeGreaterThan(out.indexOf('- Message count: 0'))
    expect(out).toContain(
      '- Workers:\n  - console: 1.7.2\n  - harness: 1.5.2\n  - llm-router: 1.3.3',
    )
  })

  it('collapses exact name: version duplicates', () => {
    const out = conversationToMarkdown(baseConversation(), [
      { name: 'harness', version: '1.5.2' },
      { name: 'harness', version: '1.5.2' },
      { name: 'harness', version: '1.5.1' },
    ])
    expect(out).toContain('- Workers:\n  - harness: 1.5.1\n  - harness: 1.5.2')
    expect(out.match(/ {2}- harness: 1\.5\.2/g)).toHaveLength(1)
  })

  it('renders (no version) when a worker has no version', () => {
    const out = conversationToMarkdown(baseConversation(), [
      { name: 'browser' },
    ])
    expect(out).toContain('- Workers:\n  - browser: (no version)')
  })

  it('renders _(unavailable)_ when workers is null', () => {
    const out = conversationToMarkdown(baseConversation(), null)
    expect(out).toContain('- Workers: _(unavailable)_')
  })

  it('renders _(none connected)_ when workers is an empty array', () => {
    const out = conversationToMarkdown(baseConversation(), [])
    expect(out).toContain('- Workers: _(none connected)_')
  })

  it('omits the Workers line entirely when workers is undefined', () => {
    const out = conversationToMarkdown(baseConversation())
    expect(out).not.toContain('- Workers')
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

describe('fetchWorkerVersions', () => {
  beforeEach(() => {
    mockCall.mockReset()
  })

  it('calls engine::workers::list with a 2s timeout and maps name/version', async () => {
    mockCall.mockResolvedValue({
      workers: [
        { id: 'w1', name: 'harness', version: '1.5.2', status: 'connected' },
        { id: 'w2', name: null, version: '0.2.4', status: 'connected' },
        { id: 'w3', name: 'browser', version: null, status: 'connected' },
      ],
    })
    const out = await fetchWorkerVersions()
    expect(mockCall).toHaveBeenCalledWith(
      'engine::workers::list',
      {},
      { timeoutMs: 2000 },
    )
    expect(out).toEqual([
      { name: 'harness', version: '1.5.2' },
      { name: 'w2', version: '0.2.4' },
      { name: 'browser', version: undefined },
    ])
  })

  it('returns null when the call rejects (timeout or error)', async () => {
    mockCall.mockRejectedValue(new Error('timeout'))
    await expect(fetchWorkerVersions()).resolves.toBeNull()
  })

  it('returns null when the response has no workers array', async () => {
    mockCall.mockResolvedValue({ nope: true })
    await expect(fetchWorkerVersions()).resolves.toBeNull()
  })

  it('skips malformed entries but keeps valid ones', async () => {
    mockCall.mockResolvedValue({
      workers: [null, 42, { version: '9.9.9' }, { id: 'ok', version: '1.0.0' }],
    })
    await expect(fetchWorkerVersions()).resolves.toEqual([
      { name: 'ok', version: '1.0.0' },
    ])
  })
})

describe('buildExportFilename with suffix', () => {
  it('inserts the suffix between id and timestamp', () => {
    const filename = buildExportFilename(baseConversation(), 'full')
    expect(filename).toMatch(/^iii-session-conv-123-full-\d{8}-\d{4}\.md$/)
  })
})

describe('conversationToMarkdown — sub-agents bullet', () => {
  it('renders the count after the workers block', () => {
    const out = conversationToMarkdown(baseConversation(), [], 3)
    const workersIdx = out.indexOf('- Workers:')
    const subIdx = out.indexOf('- Sub-agents: 3')
    expect(workersIdx).toBeGreaterThan(-1)
    expect(subIdx).toBeGreaterThan(workersIdx)
  })

  it('renders _(unavailable)_ when discovery failed (null)', () => {
    const out = conversationToMarkdown(baseConversation(), [], null)
    expect(out).toContain('- Sub-agents: _(unavailable)_')
  })

  it('omits the bullet entirely when undefined', () => {
    const out = conversationToMarkdown(baseConversation(), [])
    expect(out).not.toContain('- Sub-agents')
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

describe('exportAsMarkdown', () => {
  const stored = [
    {
      entry_id: 'e1',
      message: {
        role: 'user',
        content: [{ type: 'text', text: 'from the start' }],
        timestamp: 1,
      },
    },
  ]
  const answer = (transcript: unknown) =>
    mockCall.mockImplementation((id: string) =>
      id === 'session::messages'
        ? transcript instanceof Error
          ? Promise.reject(transcript)
          : Promise.resolve({ messages: transcript, next_cursor: null })
        : Promise.resolve({ workers: [] }),
    )
  const hello: Message = {
    id: 'u9',
    role: 'user',
    content: 'the end',
    createdAt: 9,
  }

  it('reads the chat, whatever is loaded of it here', async () => {
    answer(stored)
    const closed = { ...baseConversation(), hydrated: false }
    expect(await exportAsMarkdown(closed)).toContain('from the start')
    // A local row of the page (a notice) isn't part of the chat.
    const loaded = { ...baseConversation([hello]), hydrated: true }
    const out = await exportAsMarkdown(loaded)
    expect(out).toContain('from the start')
    expect(out).not.toContain('the end')
  })

  it('fails rather than leaving a hole, also after a load that failed', async () => {
    answer(new Error('offline'))
    // What a failed load leaves behind: it counts as loaded.
    const failed = { ...baseConversation([hello]), hydrated: true }
    await expect(exportAsMarkdown(failed)).rejects.toThrow('offline')
    // A draft is only here.
    const draft = { ...failed, draft: true }
    expect(await exportAsMarkdown(draft)).toContain('the end')
  })

  it('names the pictures of a reply without fetching them', async () => {
    answer([
      {
        entry_id: 'e1',
        message: {
          role: 'assistant',
          content: [{ type: 'image', mime: 'image/png', attachment_id: 'a1' }],
          timestamp: 1,
        },
      },
    ])
    expect(await exportAsMarkdown(baseConversation())).toContain(
      '## Assistant\n**Pictures:** `image 1` (image/png)',
    )
    expect(mockCall).toHaveBeenCalledWith(
      'session::messages',
      expect.objectContaining({ include_image_data: false }),
      undefined,
    )
  })
})
