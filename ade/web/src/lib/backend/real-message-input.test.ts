import { describe, expect, it } from 'vitest'
import { buildMessageInput, queuedText } from './real'

const image = { type: 'image' as const, mime: 'image/png', data: 'AAAA' }
const file = {
  type: 'file' as const,
  attachment_id: 'a_1',
  name: 'report.pdf',
  mime: 'application/pdf',
  size: 10,
}

describe('buildMessageInput', () => {
  // Prevents: Claude Code or an ACP agent answering `/skill:…` with "unknown
  // command", because the message starts with it; and a chat of iii's named
  // after the skill's text instead of the person's words.
  it('puts a skill before a message that starts with it, for other agents', () => {
    const texts = (prompt: string, harness?: string) => {
      const message = buildMessageInput(
        prompt,
        ['<skill id="a">A</skill>'],
        [],
        [],
        false,
        harness,
      )
      if (typeof message === 'string') throw new Error('no blocks')
      return message.content.map((block) => 'text' in block && block.text)
    }
    expect(texts('/skill:a do it', 'claude-code')).toEqual([
      '<skill id="a">A</skill>',
      '/skill:a do it',
    ])
    expect(texts('do /skill:a', 'claude-code')).toEqual([
      'do /skill:a',
      '<skill id="a">A</skill>',
    ])
    for (const own of [undefined, 'iii']) {
      expect(texts('/skill:a do it', own)).toEqual([
        '/skill:a do it',
        '<skill id="a">A</skill>',
      ])
    }
  })

  /* The string form keeps the common send byte-identical to what it always
     was; anything attached switches to the structured message. */
  it('keeps the string sugar only when nothing is attached', () => {
    expect(buildMessageInput('hi', [], [], [])).toBe('hi')
    expect(buildMessageInput('hi', ['<attached-file />'])).not.toBe('hi')
    expect(buildMessageInput('hi', [], [image])).not.toBe('hi')
    expect(buildMessageInput('hi', [], [], [file])).not.toBe('hi')
  })

  it('orders text, then file references, then images', () => {
    const message = buildMessageInput(
      'hi',
      ['<attached-file />'],
      [image],
      [file],
    )
    expect(message).toMatchObject({
      role: 'user',
      content: [
        { type: 'text', text: 'hi' },
        { type: 'text', text: '<attached-file />' },
        file,
        image,
      ],
    })
  })

  it('sends a picture alone without a blank text block', () => {
    const message = buildMessageInput('', [], [image], [file])
    expect(message).toMatchObject({ content: [file, image] })
    expect((message as { content: unknown[] }).content).toHaveLength(2)
  })

  it('lays a reference whose chip sat inside the words between them', () => {
    const message = buildMessageInput(
      'see  now',
      ['<attached-file />'],
      [image],
      [{ ...file, offset: 4 }],
    )
    expect(message).toMatchObject({
      content: [
        { type: 'text', text: 'see ' },
        file,
        { type: 'text', text: ' now' },
        { type: 'text', text: '<attached-file />' },
        image,
      ],
    })
    // The place is this side's alone: it never reaches the wire.
    const sent = message as { content: Array<Record<string, unknown>> }
    expect(sent.content[1]).not.toHaveProperty('offset')
  })

  it('sends each picture where the sentence names it, then the file texts', () => {
    const at = (id: string, offset: number) => ({ attachment_id: id, offset })
    const reference = { ...file, name: 'image.png', mime: 'image/png' }
    const message = buildMessageInput(
      'make  look like',
      ['<attached-file />'],
      [
        { ...image, ...at('a', 5) },
        { ...image, ...at('b', 15) },
      ],
      [
        { ...reference, ...at('a', 5) },
        { ...reference, ...at('b', 15) },
      ],
    ) as { content: Array<Record<string, unknown>> }
    expect(
      message.content.map(
        (block) => block.text ?? [block.type, block.attachment_id],
      ),
    ).toEqual([
      'make ',
      ['file', 'a'],
      ['image', 'a'],
      ' look like',
      ['file', 'b'],
      ['image', 'b'],
      '<attached-file />',
    ])
    for (const block of message.content) {
      expect(block).not.toHaveProperty('offset')
    }
  })

  it('carries a file reference alone, without an expansion', () => {
    const message = buildMessageInput('hi', [], [], [file])
    expect(message).toMatchObject({
      content: [{ type: 'text', text: 'hi' }, file],
    })
  })
})

describe('queuedText', () => {
  it('is the words of a waiting message, without the marks of its files', () => {
    expect(
      queuedText([
        { type: 'text', text: 'make @attachment(id="a") red' },
        { type: 'file', attachment_id: 'a' },
      ]),
    ).toBe('make  red')
    expect(
      queuedText([
        { type: 'text', text: 'make ' },
        { type: 'file', attachment_id: 'a' },
        { type: 'text', text: ' red' },
      ]),
    ).toBe('make \n red')
    expect(queuedText()).toBe('')
  })
})
