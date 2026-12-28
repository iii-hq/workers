import { describe, expect, it } from 'vitest'
import {
  draftToReturn,
  nextHistoryTarget,
  type QueuedForEdit,
  queuedTargetFor,
} from './queue-history'

const list: QueuedForEdit[] = [
  { id: 'a', text: 'first', attachments: [] },
  { id: 'b', text: 'second', attachments: [] },
  { id: 'c', text: 'third', attachments: [] },
]

/** Shorthand: the loaded target id, or 'noop'. */
function nav(
  browseId: string | null,
  current: string,
  dir: 'up' | 'down',
): string | null | 'noop' {
  const r = nextHistoryTarget(list, browseId, current, dir)
  return r.kind === 'noop' ? 'noop' : r.target.id
}

describe('nextHistoryTarget', () => {
  it('↑ from a blank composer enters at the newest', () => {
    expect(nav(null, '', 'up')).toBe('c')
  })

  it('↑ walks older, then clamps at the oldest', () => {
    expect(nav('c', 'third', 'up')).toBe('b')
    expect(nav('b', 'second', 'up')).toBe('a')
    expect(nav('a', 'first', 'up')).toBe('noop')
  })

  it('↓ walks newer, then exits to a live draft past the newest', () => {
    expect(nav('a', 'first', 'down')).toBe('b')
    expect(nav('b', 'second', 'down')).toBe('c')
    const exit = nextHistoryTarget(list, 'c', 'third', 'down')
    expect(exit).toEqual({
      kind: 'load',
      target: { id: null, text: '', attachments: [] },
    })
  })

  it('↓ from a live draft is a caret move, never enters browse', () => {
    expect(nav(null, '', 'down')).toBe('noop')
    expect(nav(null, 'typing', 'down')).toBe('noop')
  })

  it('never navigates once the editor is edited (pristine gate)', () => {
    // Browsing b but the text no longer matches → protect the edit.
    expect(nav('b', 'second, edited', 'up')).toBe('noop')
    expect(nav('b', 'second, edited', 'down')).toBe('noop')
    // A live draft with text is protected too.
    expect(nav(null, 'half-written', 'up')).toBe('noop')
  })

  it('loads the message text + attachments verbatim', () => {
    const withAttach: QueuedForEdit[] = [
      {
        id: 'x',
        text: 'hi',
        attachments: [{ id: 'f', name: 'a.txt', size: 1, type: 'text/plain' }],
      },
    ]
    const r = nextHistoryTarget(withAttach, null, '', 'up')
    expect(r).toEqual({
      kind: 'load',
      target: withAttach[0],
    })
  })

  it('an attachment-only edit is an edit: ↑/↓ leave it in the composer', () => {
    const chip = { id: 'f', name: 'a.txt', size: 1, type: 'text/plain' }
    const other = { id: 'g', name: 'b.txt', size: 1, type: 'text/plain' }
    const withAttach: QueuedForEdit[] = [
      { id: 'x', text: 'hi', attachments: [chip] },
      { id: 'y', text: 'there', attachments: [] },
    ]
    // Same text, a chip removed / swapped: not pristine.
    expect(nextHistoryTarget(withAttach, 'x', 'hi', 'down', []).kind).toBe(
      'noop',
    )
    expect(nextHistoryTarget(withAttach, 'x', 'hi', 'down', [other]).kind).toBe(
      'noop',
    )
    // A chip added to a message that had none: not pristine either.
    expect(nextHistoryTarget(withAttach, 'y', 'there', 'up', [chip]).kind).toBe(
      'noop',
    )
    // Untouched text and chips still navigate.
    expect(nextHistoryTarget(withAttach, 'x', 'hi', 'down', [chip]).kind).toBe(
      'load',
    )
  })

  it('clamps when the browsed id has left the list', () => {
    // Browsing a stale id (drained) with its old text: not pristine vs '' →
    // noop until the composer resets the cursor.
    expect(nav('gone', 'orphaned text', 'up')).toBe('noop')
  })
})

it('a message with a file is unchanged although its chip brings a blank', () => {
  const file = { id: 'f', name: 'log.txt', type: 'text/plain', size: 1 }
  const list = [{ id: 'a', text: 'read it', attachments: [file] }]
  expect(nextHistoryTarget(list, 'a', ' read it', 'down', [file]).kind).toBe(
    'load',
  )
  expect(nextHistoryTarget(list, 'a', ' read it!', 'down', [file]).kind).toBe(
    'noop',
  )
})

describe('queuedTargetFor (the strip Edit)', () => {
  const list = [
    { id: 'a', text: 'first', attachments: [] },
    { id: 'b', text: 'second', attachments: [] },
  ]

  it('loads the named message from a blank draft', () => {
    expect(queuedTargetFor(list, null, '', 'a')).toEqual({
      kind: 'load',
      target: list[0],
    })
  })

  it('moves from one unedited browsed message to another', () => {
    expect(queuedTargetFor(list, 'b', 'second', 'a')).toEqual({
      kind: 'load',
      target: list[0],
    })
  })

  it('opens beside a draft, but never over an edit', () => {
    expect(queuedTargetFor(list, null, 'typing', 'a')).toEqual({
      kind: 'load',
      target: list[0],
    })
    expect(queuedTargetFor(list, 'b', 'second, edited', 'a')).toEqual({
      kind: 'noop',
    })
  })

  it('does nothing for the message already loaded or one no longer queued', () => {
    expect(queuedTargetFor(list, 'a', 'first', 'a')).toEqual({ kind: 'noop' })
    expect(queuedTargetFor(list, null, '', 'gone')).toEqual({ kind: 'noop' })
  })
})

describe('draftToReturn', () => {
  const file = { id: 'f', name: 'plan.txt', type: 'text/plain', size: 1 }

  it('takes the file as stored and its place from the editor', () => {
    expect(
      draftToReturn(
        { text: '  read it', attachments: [{ ...file, offset: 4 }] },
        {
          text: '  read it',
          attachments: [{ ...file, attachmentId: 'stored' }],
        },
      ),
    ).toEqual({
      text: '  read it',
      attachments: [{ ...file, attachmentId: 'stored', offset: 6 }],
    })
  })

  it('takes what is stored when words joined it meanwhile', () => {
    const stored = { text: 'read it\n\nand this', attachments: [file] }
    expect(
      draftToReturn(
        { text: 'read it', attachments: [{ ...file, offset: 4 }] },
        stored,
      ),
    ).toEqual(stored)
  })

  it('is what was in the editor when nobody stores a draft', () => {
    const aside = { text: 'read it', attachments: [] }
    expect(draftToReturn(aside, undefined)).toBe(aside)
    expect(draftToReturn(null, undefined)).toEqual({
      text: '',
      attachments: [],
    })
  })
})
