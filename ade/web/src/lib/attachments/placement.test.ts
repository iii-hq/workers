import { describe, expect, it } from 'vitest'
import type { Attachment } from '@/types/chat'
import {
  type PlacedFileBlock,
  placeFileBlocks,
  promptPieces,
  shiftOffsets,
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

describe('placeFileBlocks', () => {
  it('lays each reference between the words where its chip sat', () => {
    expect(
      placeFileBlocks('compare  with !', [file('a', 8), file('b', 14)]),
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

  it('leaves references at the end or without a place after everything', () => {
    expect(placeFileBlocks('hi', [file('a', 2), file('b')])).toEqual({
      lead: [{ type: 'text', text: 'hi' }],
      rest: [wire('a'), wire('b')],
    })
  })

  it('puts a chip at the start ahead of the words', () => {
    expect(placeFileBlocks(' hi', [file('a', 0)]).lead).toEqual([
      wire('a'),
      { type: 'text', text: ' hi' },
    ])
  })

  it('never sends a blank text block', () => {
    // "[a] [b] go": the space between the chips stays with the words after.
    expect(placeFileBlocks('  go', [file('a', 0), file('b', 1)]).lead).toEqual([
      wire('a'),
      wire('b'),
      { type: 'text', text: '  go' },
    ])
    expect(placeFileBlocks('', [file('a')])).toEqual({
      lead: [],
      rest: [wire('a')],
    })
    expect(placeFileBlocks(' ', [])).toEqual({ lead: [], rest: [] })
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
