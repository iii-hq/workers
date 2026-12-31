import { describe, expect, it } from 'vitest'
import { entrySegments } from '@/lib/sessions/entry-mapper'
import type { Conversation, Message } from '@/types/chat'
import { isSavedChat, savedMessages, typedText } from './chat'

const message = (fields: Partial<Message> & { role: Message['role'] }) =>
  ({ id: 'm', createdAt: 1, ...fields }) as Message

describe('what is kept of a chat', () => {
  it('is what the person typed and the agent answered, as text', () => {
    const saved = savedMessages([
      message({ id: 'q', role: 'user', content: 'Which day is it?' }),
      message({
        id: 'a',
        role: 'assistant',
        content: 'Sunday.',
        model: 'some-model',
        pictures: [{ id: 'p', name: 'cat.png' } as never],
      }),
    ])
    expect(saved).toEqual([
      { id: 'q', role: 'user', text: 'Which day is it?', at: 1 },
      { id: 'a', role: 'assistant', text: 'Sunday.', at: 1 },
    ])
  })

  it('leaves out what the agent did, and what no person typed', () => {
    const saved = savedMessages([
      message({ role: 'thought', content: 'hm' } as never),
      message({
        role: 'function-call',
        functionId: 'shell::exec',
        input: { command: 'PRIVATE' },
      } as never),
      message({ role: 'system', content: 'a notice' } as never),
      message({ role: 'user', content: 'child done', notification: true }),
      message({ role: 'user', content: 'a task', spawn: true }),
      message({ role: 'user', content: 'a reaction', reaction: true }),
      message({ role: 'user', content: 'try again', validation: true }),
      message({
        role: 'user',
        content: 'still sending',
        upload: { phase: 'reading', done: 0, total: 1 },
      }),
      message({ role: 'assistant', content: 'half a', streaming: true }),
      message({ role: 'assistant', content: '  ' }),
    ])
    expect(saved).toEqual([])
  })

  it('leaves out everything that was put into a message for the person', () => {
    const block = (text: string) => ({ type: 'text' as const, text })
    const segments = entrySegments({
      entry_id: 'q',
      message: {
        role: 'user',
        timestamp: 1,
        content: [
          block('/review #file(a.rs) with #db::row please'),
          block(
            '<attached-file path="a.rs" size="7">\nPRIVATE\n</attached-file>',
          ),
          block('<command name="review">\nPRIVATE\n\nPRIVATE\n</command>'),
          block('<skill id="coder/index">\nPRIVATE\n</skill>'),
          block('<mention id="db::row">\nPRIVATE\n</mention>'),
          { type: 'image', mime: 'image/png', data: 'UFJJVkFURQ==' },
          {
            type: 'file',
            attachment_id: 'att-1',
            name: 'a.rs',
            mime: 'text/plain',
            size: 7,
          },
        ],
      },
    })
    const saved = savedMessages(segments)
    expect(saved).toEqual([
      {
        id: 'q',
        role: 'user',
        text: '/review #file(a.rs) with #db::row please …',
        at: 1,
      },
    ])
  })

  it('ends the text at the first block', () => {
    for (const block of [
      '<ide_selection>The user selected PRIVATE</ide_selection>',
      '<ide_selection>The user selected\nPRIVATE\n</ide_selection>',
      '<command name="x">\n</command>\n<command name="y">\nPRIVATE\n</command>',
      '<node-input title="a > b">\nPRIVATE\n</node-input>',
      '<local-command-stdout>PRIVATE</local-command-stdout>',
    ]) {
      expect(typedText(`Look at this ${block} and that`)).toBe('Look at this …')
      expect(typedText(block)).toBe('')
    }
  })

  it('keeps what was typed about markup', () => {
    for (const text of [
      'Why?\n\n```\nif (a < b) return\n```',
      'What does <br> do, and <b>this</b>?',
      'a <T>\nis generic',
    ])
      expect(typedText(text)).toBe(text)
  })

  it('is quick on a long page of markup', () => {
    const page = '<li>one\n<br>\n'.repeat(40_000)
    const from = performance.now()
    expect(typedText(page)).toBe(page.trim())
    expect(performance.now() - from).toBeLessThan(500)
  })

  it('is quick on one line with many different tags', () => {
    const page = Array.from({ length: 20_000 }, (_, n) => `<item${n}>`).join('')
    const from = performance.now()
    expect(typedText(page)).toBe(page)
    expect(performance.now() - from).toBeLessThan(500)
  })

  it('uses the last exact closing tag and the first matching block', () => {
    expect(typedText('See <A>\n</a> and <A:x>\n</A:x>')).toBe(
      'See <A>\n</a> and …',
    )
    expect(typedText('See <a>one</a>\n<b>two\n</b></a>')).toBe('See …')
    expect(typedText('See\n<a>one</a>\n')).toBe('See\n<a>one</a>')
  })

  it('leaves out a reply that was stopped, failed or never finished', () => {
    const reply = (extra: object) =>
      message({ role: 'assistant', content: 'half a', ...extra })
    expect(
      savedMessages([
        reply({ stopReason: 'aborted' }),
        reply({ stopReason: 'error' }),
        reply({ stopReason: 'end', unfinished: true }),
      ]),
    ).toEqual([])
    const [dead] = entrySegments({
      entry_id: 'a',
      message: {
        role: 'assistant',
        content: [{ type: 'text', text: 'half a' }],
        stop_reason: 'end',
        streaming: true,
        model: 'm',
        provider: 'p',
        timestamp: 1,
      },
    })
    expect(savedMessages([dead])).toEqual([])
  })

  it('leaves out a picture that is written into the text', () => {
    const content = 'Here: ![cat](data:image/png;base64,UFJJVkFURQ==) see?'
    const [saved] = savedMessages([message({ role: 'assistant', content })])
    expect(saved.text).toBe('Here: ![cat]() see?')
  })

  it('leaves out chats that no person writes in, or that open with a call', () => {
    const chat = (extra: object) =>
      ({ id: 'c', kind: 'user', ...extra }) as unknown as Conversation
    expect(isSavedChat(chat({}))).toBe(true)
    expect(isSavedChat(chat({ draft: true }))).toBe(false)
    expect(isSavedChat(chat({ kind: 'automation' }))).toBe(false)
    expect(
      isSavedChat(chat({ sessionMetadata: { side_chat_question: 'call-1' } })),
    ).toBe(false)
  })

  it('keeps no secret with a known shape, whoever wrote it', () => {
    const texts = savedMessages([
      message({ role: 'user', content: 'use password hunter2-PASTED' }),
      message({ role: 'assistant', content: 'Set `KEY=a1b2c3d4e5f6`.' }),
    ]).map(({ text }) => text)
    expect(texts).toEqual(['use password [masked]', 'Set `KEY=[masked]`.'])
  })

  it('keeps nothing of a message whose secrets cannot be told', () => {
    // So long that the patterns give up.
    const endless = `-----BEGIN PRIVATE KEY-----${'MIIE '.repeat(8_000_000)}`
    const texts = savedMessages([
      message({ role: 'user', content: 'Water the beans' }),
      message({ role: 'assistant', content: endless }),
    ]).map(({ text }) => text)
    expect(JSON.stringify(texts)).not.toContain('MIIE')
    expect(texts).toContain('Water the beans')
  })

  it('is the last thirty, in order', () => {
    const all = Array.from({ length: 40 }, (_, n) =>
      message({ role: 'user', content: `line ${n}` }),
    )
    const saved = savedMessages(all)
    expect(saved).toHaveLength(30)
    expect(saved[0].text).toBe('line 10')
    expect(saved[29].text).toBe('line 39')
  })
})
