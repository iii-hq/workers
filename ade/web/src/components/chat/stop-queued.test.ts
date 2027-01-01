import { describe, expect, it, vi } from 'vitest'
import {
  draftWithPulledBack,
  filesWithPulledBack,
  missingFromComposer,
  pullBackQueued,
  pulledBackNotice,
} from './stop-queued'

const rows = [
  { id: 'e_q1', text: 'queued A: say apple' },
  { id: 'e_q2', text: 'queued B: say pear' },
]

describe('pullBackQueued', () => {
  it('takes every still-parked message back out of the queue', async () => {
    const unqueue = vi.fn(async () => true)
    const { restored, kept } = await pullBackQueued(rows, unqueue)
    expect(unqueue.mock.calls).toEqual([['e_q1'], ['e_q2']])
    expect(restored).toEqual(rows)
    expect(kept).toEqual([])
  })

  it('keeps a message the agent already took, and one that could not be taken back', async () => {
    const unqueue = vi.fn(async (id: string) => {
      if (id === 'e_q2') throw new Error('timeout')
      return false
    })
    const { restored, kept } = await pullBackQueued(rows, unqueue)
    expect(restored).toEqual([])
    expect(kept).toEqual(rows)
  })

  it('an older backend that answers nothing counts as taken back', async () => {
    const { restored } = await pullBackQueued(rows, async () => undefined)
    expect(restored).toEqual(rows)
  })
})

describe('draftWithPulledBack', () => {
  it('returns the queued messages in order, then what was being typed', () => {
    expect(draftWithPulledBack('  and this  ', rows)).toBe(
      'queued A: say apple\n\nqueued B: say pear\n\nand this',
    )
  })

  it('a message with only attachments adds no text', () => {
    expect(draftWithPulledBack(undefined, [{ id: 'e', text: '' }])).toBe('')
  })
})

describe('pulledBackNotice', () => {
  it('says the message was not sent and where it went', () => {
    expect(pulledBackNotice(1)).toBe(
      'Your queued message was not sent. It is back in the composer.',
    )
    expect(pulledBackNotice(2)).toBe(
      'Your 2 queued messages were not sent. They are back in the composer.',
    )
  })
})

describe('filesWithPulledBack', () => {
  const file = (id: string, offset?: number) => ({
    id,
    name: id,
    size: 1,
    type: 'text/plain',
    ...(offset === undefined ? {} : { offset }),
  })

  it('keeps each file at its place in its own message', () => {
    const rows = [
      { id: '1', text: 'one', attachments: [file('a', 2)] },
      { id: '2', text: ' two ', attachments: [file('b', 1), file('c')] },
    ]
    const typed = '\n typed '
    const text = draftWithPulledBack(typed, rows)
    const attached = [file('d'), file('e', 4), file('f', 8)]
    const places = filesWithPulledBack(attached, rows, typed).map((f) => [
      f.id,
      text.slice(f.offset),
    ])
    expect(places).toEqual([
      ['a', 'e\n\ntwo\n\ntyped'],
      ['b', 'wo\n\ntyped'],
      ['c', 'two\n\ntyped'],
      ['d', 'typed'],
      ['e', 'ped'],
      ['f', ''],
    ])
  })

  it('tells two files of one name apart, and leaves a stored one its name', () => {
    const shot = (id: string, attachmentId?: string) => ({
      ...file(id),
      name: 'image.png',
      attachmentId,
    })
    const rows = [
      { id: '1', text: 'one', attachments: [shot('a')] },
      { id: '2', text: 'two', attachments: [shot('b')] },
    ]
    expect(
      filesWithPulledBack([shot('c', 'a_1')], rows).map((f) => [f.id, f.name]),
    ).toEqual([
      ['a', 'image-2.png'],
      ['b', 'image-3.png'],
      ['c', 'image.png'],
    ])
    expect(
      filesWithPulledBack(
        [shot('d', 'a_2')],
        [{ id: '1', text: 'one', attachments: [shot('a'), shot('b', 'a_1')] }],
      ).map((f) => [f.id, f.name]),
    ).toEqual([
      ['a', 'image-3.png'],
      ['b', 'image.png'],
      ['d', 'image-2.png'],
    ])
  })

  it('moves a message’s files along when its blanks are cut off', () => {
    const row = { id: '1', text: '  one two \n', attachments: [file('a', 6)] }
    const end = { id: '2', text: ' end ', attachments: [file('b', 5)] }
    const text = draftWithPulledBack('typed', [row, end])
    const files = filesWithPulledBack([], [row, end], 'typed')
    expect(files.map((f) => text.slice(f.offset))).toEqual([
      'two\n\nend\n\ntyped',
      '\n\ntyped',
    ])
  })
})

describe('missingFromComposer', () => {
  const file = { id: 'a', name: 'a', size: 1, type: 'text/plain', offset: 2 }
  const copy = { id: '1', text: 'the plums', attachments: [file] }

  it.each([
    ['nothing, when words and file are there', 'the plums', [file], null],
    ['nothing, with more written around it', 'And the plums!', [file], null],
    ['all of it, when both are gone', '', [], copy],
    ['all of it, beside longer words', 'the plumsy ones', [], copy],
    ['the words alone', '', [file], { ...copy, attachments: [] }],
    [
      'the file alone',
      'the plums',
      [],
      { ...copy, text: '', attachments: [{ ...file, offset: 0 }] },
    ],
  ])('is %s', (_what, typed, attached, missing) => {
    expect(missingFromComposer(copy, typed, attached)).toEqual(missing)
  })
})
