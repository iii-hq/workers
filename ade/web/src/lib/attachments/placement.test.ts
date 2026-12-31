import { describe, expect, it } from 'vitest'
import type { Attachment } from '@/types/chat'
import {
  chipsInOrder,
  type PlacedFileBlock,
  type PlacedImageBlock,
  placeBlocks,
  promptPieces,
  shiftOffsets,
  withPlacedNames,
} from './placement'

const file = (id: string, offset?: number): PlacedFileBlock => ({
  type: 'file',
  attachment_id: id,
  name: `${id}.png`,
  mime: 'image/png',
  size: 1,
  ...(offset === undefined ? {} : { offset }),
})

const wire = (id: string) => {
  const { offset, ...block } = file(id, 0)
  void offset
  return block
}

describe('promptPieces', () => {
  it('cuts the words at each place, in reading order', () => {
    expect(promptPieces('compare  with !', [14, 8])).toEqual([
      { kind: 'text', text: 'compare ' },
      { kind: 'attachment', index: 1 },
      { kind: 'text', text: ' with ' },
      { kind: 'attachment', index: 0 },
      { kind: 'text', text: '!' },
    ])
  })

  it('puts an unplaced chip first and a place past the end at the end', () => {
    expect(promptPieces('hi', [undefined, 99, 2])).toEqual([
      { kind: 'attachment', index: 0 },
      { kind: 'text', text: 'hi' },
      { kind: 'attachment', index: 1 },
      { kind: 'attachment', index: 2 },
    ])
  })
})

describe('withPlacedNames', () => {
  const doc = { id: 'doc', name: 'plan.txt', type: 'text/plain', size: 3 }
  it('keeps adjacent files in order and spaces them at either end', () => {
    expect(
      withPlacedNames('before', [
        { ...doc, offset: 0 },
        { ...doc, id: 'next', name: 'notes.md', offset: 6 },
        { ...doc, id: 'last', name: 'list.txt', offset: 6 },
      ]),
    ).toBe('plan.txt before notes.md list.txt')
  })

  it('skips files outside the sentence and preserves punctuation', () => {
    expect(
      withPlacedNames('Check ()!', [
        { ...doc, offset: 7 },
        { ...doc, id: 'tail', offset: 9, trailing: true },
        { ...doc, id: 'extra' },
      ]),
    ).toBe('Check (plan.txt)!')
  })
})

describe('placeBlocks', () => {
  it('lays each reference between the words where its chip sat', () => {
    expect(
      placeBlocks('compare  with !', [file('a', 8), file('b', 14)]),
    ).toEqual({
      lead: [
        { type: 'text', text: 'compare ' },
        wire('a'),
        { type: 'text', text: ' with ' },
        wire('b'),
        { type: 'text', text: '!' },
      ],
      rest: [],
    })
  })

  it('leaves only a reference without a place after everything', () => {
    expect(placeBlocks('hi', [file('a', 2), file('b')])).toEqual({
      lead: [{ type: 'text', text: 'hi' }, wire('a')],
      rest: [wire('b')],
    })
  })

  it('puts a chip at the start ahead of the words', () => {
    expect(placeBlocks(' hi', [file('a', 0)]).lead).toEqual([
      wire('a'),
      { type: 'text', text: ' hi' },
    ])
  })

  it('never sends a blank text block', () => {
    // "[a] [b] go": the space between the chips stays with the words after.
    expect(placeBlocks('  go', [file('a', 0), file('b', 1)]).lead).toEqual([
      wire('a'),
      wire('b'),
      { type: 'text', text: '  go' },
    ])
    expect(placeBlocks('', [file('a')])).toEqual({
      lead: [],
      rest: [wire('a')],
    })
    expect(placeBlocks(' ', [])).toEqual({ lead: [], rest: [] })
  })
})

describe('placeBlocks with pictures', () => {
  const image = (id?: string, offset?: number): PlacedImageBlock => ({
    type: 'image',
    mime: 'image/png',
    data: id ?? 'lost',
    ...(id ? { attachment_id: id } : {}),
    ...(offset === undefined ? {} : { offset }),
  })
  const sent = (id?: string) => image(id)
  const text = (value: string) => ({ type: 'text', text: value })

  it('puts each picture right behind its reference', () => {
    expect(
      placeBlocks(
        'make  look like',
        [file('a', 5), file('b', 15), file('c')],
        [image('a', 5), image('b', 15), image('c')],
      ),
    ).toEqual({
      lead: [
        text('make '),
        wire('a'),
        sent('a'),
        text(' look like'),
        wire('b'),
        sent('b'),
      ],
      rest: [wire('c'), sent('c')],
    })
  })

  it('keeps the place of a picture that could not be stored', () => {
    // "compare [lost][a] with [lost too]"
    expect(
      placeBlocks(
        'compare  with ',
        [file('a', 8)],
        [image(undefined, 8), image('a', 8), image(undefined, 14)],
      ).lead,
    ).toEqual([
      text('compare '),
      sent(),
      wire('a'),
      sent('a'),
      text(' with '),
      sent(),
    ])
  })

  it('sends a picture once when it stands in two places', () => {
    const { lead } = placeBlocks(
      'as in , so  too',
      [file('a', 6), file('a', 11)],
      [image('a', 6)],
    )
    expect(lead.filter((block) => block.type === 'image')).toHaveLength(1)
    expect(lead.filter((block) => block.type === 'file')).toHaveLength(2)
  })
})

describe('chipsInOrder', () => {
  it('follows the draft, not the order the files were added', () => {
    const chip = (id: string): Attachment => ({
      id,
      name: id,
      size: 1,
      type: 'x',
    })
    expect(
      chipsInOrder(
        [chip('b'), chip('in code'), chip('a')],
        ['a', 'b', 'a'],
      ).map(({ id }) => id),
    ).toEqual(['a', 'b', 'in code'])
  })
})

describe('shiftOffsets', () => {
  it('moves only the places it knows', () => {
    const chips: Attachment[] = [
      { id: 'a', name: 'a', size: 1, type: 'x', offset: 3 },
      { id: 'b', name: 'b', size: 1, type: 'x' },
    ]
    expect(shiftOffsets(chips, 10).map((a) => a.offset)).toEqual([
      13,
      undefined,
    ])
  })
})
