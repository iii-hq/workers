import { readFileSync } from 'node:fs'
import { afterEach, describe, expect, it } from 'vitest'
import { buildLockedSendRequest } from '@/lib/backend/real'
import { parseHarnessCatalog, setHarnessCatalogForTests } from '@/lib/harnesses'
import type { Attachment } from '@/types/chat'
import { readMarks, writeMarks } from './marks'

const mark = (id: string) => `@attachment(id="${id}")`
const block = (id: string, offset?: number) => ({
  type: 'file' as const,
  attachment_id: id,
  name: `${id}.png`,
  mime: 'image/png',
  size: 1,
  ...(offset === undefined ? {} : { offset }),
})
const image = { type: 'image' as const, mime: 'image/png', data: 'AAAA' }
const chip = (id: string, over: Partial<Attachment> = {}): Attachment => ({
  id: `chip-${id}`,
  attachmentId: id,
  name: `${id}.png`,
  size: 1,
  type: 'image/png',
  ...over,
})
const written = (prompt: string, ...offsets: number[]) => {
  const files = offsets.map((offset, i) => block('abc'[i], offset))
  const out = writeMarks(prompt, files)
  const left = out.files.filter((file) => file.offset !== undefined)
  return [
    out.prompt.replace(/@attachment\(id="(\w)"\)/g, '<$1>'),
    ...left.map((file) => `${file.attachment_id} at ${file.offset}`),
  ]
}

const agents = (...rows: Array<[string, Record<string, boolean>]>) =>
  setHarnessCatalogForTests(
    parseHarnessCatalog({
      harnesses: rows.map(([id, capabilities]) => ({
        id,
        state: 'ready',
        capabilities,
      })),
    }),
  )

afterEach(() => setHarnessCatalogForTests(null))

describe('writeMarks', () => {
  it('puts each file where it stands, whatever order they came in', () => {
    expect(written('make  look like ', 16, 5)).toEqual([
      'make <b> look like <a>',
    ])
    expect(written('see (), ok', 5)).toEqual(['see (<a>), ok'])
    expect(written('hi', 0, 2, 2)).toEqual(['<a>hi <b><c>'])
  })

  // Prevents: a mark that no worker reads. Only this space changes the words.
  it('keeps it apart from a letter before it', () => {
    expect(written('Now and', 3)).toEqual(['Now <a> and'])
    expect(written('snake_case', 6)).toEqual(['snake_ <a>case'])
    const { prompt } = writeMarks('これを', [block('a', 2)])
    expect(prompt).toBe(`これ ${mark('a')}を`)
    expect(readMarks(prompt, [chip('a')])).toEqual({
      text: 'これ を',
      attachments: [chip('a', { offset: 3 })],
    })
  })

  // Prevents: the raw mark behind a vowel sign, a letter for the workers.
  it.each(['ดู', 'में', 'ছবি'])('keeps it apart from %s', (word) => {
    expect(written(word, word.length)).toEqual([`${word} <a>`])
  })

  // Prevents: the raw mark in what a worker reads as code, or a command or a
  // heading that is none any more.
  it('leaves the place as it is before the end of a command', () => {
    expect(written('/review this', 0, 4, 12)).toEqual([
      '/review this <c>',
      'a at 0',
      'b at 4',
    ])
    expect(written('/review this', 7)).toEqual(['/review <a> this'])
    expect(written('!ls', 0)).toEqual(['!ls', 'a at 0'])
    expect(written('# Title', 0, 1, 2)).toEqual(['# <b> <c>Title', 'a at 0'])
  })

  // Prevents: the words cut inside code, and the next mark read as code.
  it('takes the place away from what stands inside code', () => {
    expect(written('run `a b` now', 6, 10)).toEqual(['run `a b` <b>now'])
    expect(written('```\nx\n```', 6)).toEqual(['```\nx\n```'])
    const picture = { ...image, offset: 6 }
    expect(writeMarks('run `a b` now', [], [picture]).rest).toEqual([image])
    expect(written('run `ab` on  or `c`', 6, 12)).toEqual([
      'run `ab` on <b> or `c`',
    ])
  })

  it('moves what has no mark along', () => {
    const { prompt, rest } = writeMarks(
      'a b c',
      [block('x', 2)],
      [{ ...image, offset: 0 }, { ...image, offset: 4 }, image],
    )
    expect(prompt.slice(rest[1].offset)).toBe('c')
    expect(rest[0]).toEqual({ ...image, offset: 0 })
    expect(rest[2]).toEqual(image)
  })
})

// The workers read the same cases (`crates/attachment-names`).
describe('the shared cases', () => {
  const { cases } = JSON.parse(
    readFileSync(
      new URL(
        '../../../../../crates/attachment-names/fixtures/sentences.json',
        import.meta.url,
      ),
      'utf8',
    ),
  ) as {
    cases: Array<{
      name: string
      words: string
      files: Array<{ id: string; name: string; at: number }>
      sent: string
    }>
  }

  it.each(cases)('are written so: $name', ({ words, files, sent }) => {
    const placed = files.map(({ id, name, at }) => ({ ...block(id, at), name }))
    expect(writeMarks(words, placed).prompt).toBe(sent)
  })
})

describe('readMarks', () => {
  it('gives each file its place back, and the words without a mark', () => {
    const text = `make ${mark('a')} look like ${mark('b')}, please`
    const { text: words, attachments } = readMarks(text, [
      chip('b', { offset: text.length, trailing: true }),
      chip('a', { offset: text.length }),
      chip('no mark', { offset: text.length, trailing: true }),
    ])
    expect(words).toBe('make  look like , please')
    expect(attachments).toEqual([
      chip('a', { offset: 5 }),
      chip('b', { offset: 16 }),
      chip('no mark', { offset: words.length, trailing: true }),
    ])
  })

  it('is the way back of writeMarks', () => {
    const prompt = 'make  look like , please'
    const { prompt: sent } = writeMarks(prompt, [block('b', 16), block('a', 5)])
    const back = readMarks(sent, [chip('b'), chip('a')])
    expect(back.text).toBe(prompt)
    expect(back.attachments.map((a) => a.offset)).toEqual([5, 16])
  })

  it('leaves a mark in code, and of a file that is not there, in the words', () => {
    const text = `\`${mark('a')}\` ${mark('gone')} @kanban(id="a")`
    expect(readMarks(text, [chip('a')])).toEqual({
      text,
      attachments: [chip('a')],
    })
  })

  it('shows a file that is named twice at both places', () => {
    const { attachments } = readMarks(`${mark('a')} and ${mark('a')}`, [
      chip('a'),
    ])
    expect(attachments.map(({ id, offset }) => [id, offset])).toEqual([
      ['chip-a', 0],
      ['chip-a#2', 5],
    ])
  })
})

describe('a message with a file in its sentence', () => {
  const picture = {
    type: 'image' as const,
    mime: 'image/png',
    data: 'AAAA',
    attachment_id: 'a',
  }
  const content = (harness?: string) => {
    const { message } = buildLockedSendRequest('make  red', 's', 'm', {
      attachedImages: [picture],
      attachedFiles: [block('a', 5)],
      ...(harness ? { harness } : {}),
    })
    if (typeof message === 'string') throw new Error('no blocks')
    return message.content
  }

  const between = [
    { type: 'text', text: 'make ' },
    block('a'),
    picture,
    { type: 'text', text: ' red' },
  ]

  it('has no mark for an agent that never said it reads them', () => {
    expect(content()).toEqual(between)
    agents(
      ['iii', { attachments: true, attachment_mentions: true }],
      ['acp-old', { attachments: true }],
    )
    expect(content('acp-old')).toEqual(between)
    expect(content('gone')).toEqual(between)
  })

  it('says the place in its words for one that does, the file behind them', () => {
    agents(
      ['iii', { attachments: true, attachment_mentions: true }],
      ['claude-code', { attachments: true, attachment_mentions: true }],
    )
    expect(content('claude-code')).toEqual(content())
    expect(content()).toEqual([
      { type: 'text', text: `make ${mark('a')} red` },
      block('a'),
      picture,
    ])
  })
})
