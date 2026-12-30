import { readFileSync } from 'node:fs'
import Ajv from 'ajv/dist/2020'
import { strFromU8, unzipSync } from 'fflate'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { SessionMeta, TranscriptItem } from '@/lib/sessions/types'

const mockCall = vi.hoisted(() => vi.fn())
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () => Promise.resolve({ call: mockCall }),
}))

import type { Message } from '@/types/chat'
import {
  chatToJson,
  exportAllChats,
  safeFileName,
  uniqueName,
} from './export-all'
import { messagesToMarkdown } from './export-session'

const DAY = Date.UTC(2026, 11, 30)

function meta(id: string, extra: Partial<SessionMeta> = {}): SessionMeta {
  return {
    session_id: id,
    title: `Chat ${id}`,
    description: '',
    status: 'done',
    message_count: 1,
    created_at: DAY,
    updated_at: DAY,
    ...extra,
  }
}

const said = (text: string): TranscriptItem => ({
  entry_id: `e-${text}`,
  message: { role: 'user', content: [{ type: 'text', text }], timestamp: DAY },
})

interface Engine {
  pages: SessionMeta[][]
  transcripts?: Record<string, TranscriptItem[] | Error>
  files?: Record<string, Uint8Array>
  /** A session-manager from before reads in pieces. */
  wholeFiles?: boolean
}

function engine({ pages, transcripts = {}, files = {}, wholeFiles }: Engine) {
  mockCall.mockImplementation(async (fn: string, input) => {
    if (fn === 'session::list') {
      const page = Number(input.cursor ?? 0)
      return {
        sessions: pages[page],
        next_cursor: page + 1 < pages.length ? String(page + 1) : null,
      }
    }
    if (fn === 'session::messages') {
      const found = transcripts[input.session_id] ?? [said(input.session_id)]
      if (found instanceof Error) throw found
      return { messages: found }
    }
    if (fn === 'session::get-attachment') {
      const bytes = files[input.attachment_id]
      if (!bytes) return null
      const piece = wholeFiles
        ? bytes
        : bytes.slice(input.offset, input.offset + 4)
      return {
        attachment: { size: bytes.length },
        data: btoa(String.fromCharCode(...piece)),
        ...(wholeFiles ? {} : { offset: input.offset }),
      }
    }
    throw new Error(`unexpected ${fn}`)
  })
}

const run = (signal = new AbortController().signal, onProgress = vi.fn()) =>
  exportAllChats({ signal, onProgress })

/** The zip's files by path, without its one folder. */
async function unzip(blob: Blob): Promise<Record<string, Uint8Array>> {
  const entries = unzipSync(new Uint8Array(await blob.arrayBuffer()))
  return Object.fromEntries(
    Object.entries(entries).map(([path, bytes]) => [
      path.slice(path.indexOf('/') + 1),
      bytes,
    ]),
  )
}

beforeEach(() => {
  mockCall.mockReset()
})

describe('exportAllChats', () => {
  it('has every chat of every page, to read and to convert', async () => {
    engine({
      pages: [
        [meta('a'), meta('b', { metadata: { archived_at: 1 } })],
        [meta('c', { metadata: { parent_session_id: 'a' } })],
      ],
    })
    const onProgress = vi.fn()
    const result = await run(undefined, onProgress)
    expect(result.filename).toMatch(/^iii-chats-\d{8}-\d{4}\.zip$/)
    expect(result.missing).toEqual([])
    const files = await unzip(result.blob)
    expect(Object.keys(files).sort()).toEqual([
      'json/2026-12-30 Chat a.json',
      'json/2026-12-30 Chat b.json',
      'json/2026-12-30 Chat c.json',
      'markdown/2026-12-30 Chat a.md',
      'markdown/2026-12-30 Chat b.md',
      'markdown/2026-12-30 Chat c.md',
    ])
    const json = (name: string) =>
      JSON.parse(strFromU8(files[`json/2026-12-30 Chat ${name}.json`]))
    expect(json('a')).toMatchObject({
      format: 'iii-chat',
      version: 1,
      id: 'a',
      messages: [{ role: 'user', text: 'a' }],
    })
    expect(json('b').archived).toBe(true)
    expect(json('c').parent_id).toBe('a')
    expect(strFromU8(files['markdown/2026-12-30 Chat a.md'])).toContain(
      '## User\na',
    )
    expect(onProgress).toHaveBeenLastCalledWith({ done: 3, total: 3 })
    // Archived chats come only when nothing leaves them out.
    expect(mockCall.mock.calls[0][1]).not.toHaveProperty('archived')
  })

  it.each([
    ['in pieces', false],
    ['whole, from an older session-manager', true],
  ])('has the attached files, read %s', async (_, wholeFiles) => {
    const bytes = Uint8Array.from({ length: 10 }, (_, i) => i * 20)
    const file = (id: string) => ({
      type: 'file' as const,
      attachment_id: id,
      name: 'a/b.bin',
      mime: 'application/octet-stream',
      size: 10,
    })
    engine({
      pages: [[meta('a')]],
      transcripts: {
        a: [
          {
            entry_id: 'e1',
            message: {
              role: 'user',
              content: [{ type: 'text', text: 'look' }, file('f1'), file('f2')],
              timestamp: DAY,
            },
          },
        ],
      },
      files: { f1: bytes, f2: bytes },
      wholeFiles,
    })
    const { blob, missing } = await run()
    expect(missing).toEqual([])
    const files = await unzip(blob)
    const folder = 'files/2026-12-30 Chat a'
    expect(files[`${folder}/a b.bin`]).toEqual(bytes)
    expect(files[`${folder}/a b (2).bin`]).toEqual(bytes)
    const chat = JSON.parse(strFromU8(files['json/2026-12-30 Chat a.json']))
    expect(chat.messages[0].attachments[1]).toMatchObject({
      file: `${folder}/a b (2).bin`,
      size: 10,
    })
  })

  it('has the original of a picture, not the smaller one the model saw', async () => {
    const original = Uint8Array.of(1, 2, 3, 4, 5)
    engine({
      pages: [[meta('a')]],
      transcripts: {
        a: [
          {
            entry_id: 'e1',
            message: {
              role: 'user',
              content: [
                {
                  type: 'file',
                  attachment_id: 'f1',
                  name: 'shot.png',
                  mime: 'image/png',
                  size: 5,
                },
                { type: 'image', mime: 'image/jpeg', data: btoa('small') },
              ],
              timestamp: DAY,
            },
          },
        ],
      },
      files: { f1: original },
    })
    const files = await unzip((await run()).blob)
    expect(files['files/2026-12-30 Chat a/shot.png']).toEqual(original)
  })

  it('stops with a word when a zip cannot count its files', async () => {
    engine({
      pages: [Array.from({ length: 32_768 }, (_, i) => meta(`s${i}`))],
    })
    await expect(run()).rejects.toThrow('do not fit in one zip file')
  }, 60_000)

  it('keeps the rest when a chat or a file cannot be read, and names it', async () => {
    engine({
      pages: [[meta('a'), meta('b')]],
      transcripts: {
        a: new Error('damaged'),
        b: [
          {
            entry_id: 'e1',
            message: {
              role: 'user',
              content: [
                {
                  type: 'file',
                  attachment_id: 'gone',
                  name: 'plan.pdf',
                  mime: 'application/pdf',
                  size: 3,
                },
              ],
              timestamp: DAY,
            },
          },
        ],
      },
    })
    const { blob, missing } = await run()
    expect(missing.sort()).toEqual(['Chat a', 'plan.pdf (Chat b)'])
    expect(Object.keys(await unzip(blob)).sort()).toEqual([
      'json/2026-12-30 Chat b.json',
      'markdown/2026-12-30 Chat b.md',
    ])
  })

  it('leaves out chats nothing was written in', async () => {
    engine({ pages: [[meta('a'), meta('b')]], transcripts: { a: [] } })
    const { blob, missing } = await run()
    expect(missing).toEqual([])
    expect(Object.keys(await unzip(blob))).toHaveLength(2)
  })

  it('fails instead of saving an empty zip', async () => {
    engine({
      pages: [[meta('a')]],
      transcripts: { a: new Error('engine offline') },
    })
    await expect(run()).rejects.toThrow('engine offline')
    engine({ pages: [[]] })
    await expect(run()).rejects.toThrow('no chats')
  })

  it('stops reading once cancelled', async () => {
    engine({ pages: [Array.from({ length: 40 }, (_, i) => meta(`s${i}`))] })
    const cancel = new AbortController()
    const progress = vi.fn(({ done }: { done: number }) => {
      if (done === 1) cancel.abort()
    })
    await expect(run(cancel.signal, progress)).rejects.toThrow()
    const reads = mockCall.mock.calls.filter(([fn]) => fn !== 'session::list')
    expect(reads.length).toBeLessThan(10)
  })
})

describe('iii-chat JSON', () => {
  const source = readFileSync(
    new URL('../../../docs/iii-chat.schema.json', import.meta.url),
    'utf8',
  )
  const schema = JSON.parse(source)
  const compile = (from: object) =>
    new Ajv({
      allErrors: true,
      formats: {
        'date-time': /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/,
      },
    }).compile(from)
  // A reader lets a field pass that a later export adds. What is written
  // today has none the schema does not name.
  const validate = compile(
    JSON.parse(source, (_, value) =>
      value?.type === 'object' && value.properties
        ? { ...value, additionalProperties: false }
        : value,
    ),
  )
  const check = (chat: unknown) => {
    validate(chat)
    return validate.errors ?? []
  }
  const shot = { id: 'p', name: 'shot.png', size: 0, type: 'image/png' }
  const messages: Message[] = [
    {
      id: '1',
      role: 'user',
      content: 'Look at this',
      attachments: [shot],
      createdAt: DAY,
    },
    {
      id: '2',
      role: 'user',
      content: '[notification] tick',
      notification: true,
      createdAt: DAY,
    },
    {
      id: '3',
      role: 'thought',
      content: 'Hmm',
      durationMs: 0,
      createdAt: DAY,
    },
    {
      id: '4',
      role: 'function-call',
      functionId: 'shell::exec',
      description: 'List files',
      input: { command: 'ls' },
      output: { stdout: 'a' },
      createdAt: DAY,
    },
    {
      id: '5',
      role: 'function-call',
      functionId: 'shell::exec',
      input: null,
      createdAt: DAY,
    },
    {
      id: '6',
      role: 'assistant',
      content: 'Done',
      model: 'openai::gpt-5',
      createdAt: DAY,
    },
    {
      id: '7',
      role: 'system',
      kind: 'model-note',
      content: 'Note to the model',
      note: { label: 'memory', text: 'Likes tea' },
      createdAt: DAY,
    },
  ]

  it('keeps to its schema, with every role', () => {
    const full = meta('a', {
      description: 'About',
      kind: 'user',
      metadata: { model: 'openai::gpt-5', archived_at: 1, side_chat_of: 'b' },
    })
    const saved = new Map([[shot, { path: 'files/a/shot.png', size: 7 }]])
    const chat = JSON.parse(chatToJson(full, messages, saved))
    expect(check(chat)).toEqual([])
    expect(new Set(chat.messages.map((m: Message) => m.role))).toEqual(
      new Set(['user', 'thinking', 'function_call', 'assistant', 'system']),
    )
    expect(check(JSON.parse(chatToJson(meta('a'), [], new Map())))).toEqual([])
  })

  it('keeps the event an old reaction task came with', () => {
    const task: Message = {
      id: 'r',
      role: 'user',
      content: 'Review the event',
      reaction: true,
      reactionEvent: { label: 'event', json: '{"ticket":42}' },
      createdAt: DAY,
    }
    const text = 'Review the event\n\n<event>\n{"ticket":42}\n</event>'
    const [message] = JSON.parse(
      chatToJson(meta('a'), [task], new Map()),
    ).messages
    expect(message).toMatchObject({ automated: true, text })
    expect(messagesToMarkdown([task])).toContain(text)
  })

  it('has an example that keeps to it, and lets a later field pass', () => {
    expect(schema.examples).toHaveLength(1)
    expect(check(schema.examples[0])).toEqual([])
    const [example] = schema.examples
    const later = {
      ...example,
      extra: true,
      messages: example.messages.map((m: object) => ({ ...m, extra: true })),
    }
    expect(compile(schema)(later)).toBe(true)
    expect(check(later)).not.toEqual([])
    expect(compile(schema)({ ...example, version: 2 })).toBe(false)
  })
})

describe('file names', () => {
  it('drops what a file system refuses', () => {
    expect(safeFileName('../etc: "a/b" <c>?', 'x')).toBe('etc a b c')
    expect(safeFileName('Čau, 世界 🎉', 'x')).toBe('Čau, 世界 🎉')
    expect(safeFileName(' .. ', 'Untitled')).toBe('Untitled')
  })

  it('tells two of the same name apart, whatever their case', () => {
    const taken = new Set<string>()
    expect(uniqueName(taken, 'Plan.md')).toBe('Plan.md')
    expect(uniqueName(taken, 'plan.md')).toBe('plan (2).md')
    expect(uniqueName(taken, 'plan')).toBe('plan')
  })
})
