import { describe, expect, it } from 'vitest'
import type { AssistantMessage, Message } from '@/types/chat'
import {
  isTimelineMinimapTurnVisible,
  resolveTimelineMinimapCurrentIndex,
  resolveTimelineMinimapHasPersistentGutter,
  resolveTimelineMinimapHeight,
  resolveTimelineMinimapHitStrip,
  resolveTimelineMinimapIndexFromPointer,
  resolveTimelineMinimapMarkCount,
  resolveTimelineMinimapMarkIndex,
  resolveTimelineMinimapNavigationInteractive,
  resolveTimelineMinimapVisibleRange,
  TIMELINE_MINIMAP_TARGET_OFFSET,
} from './timeline-minimap-geometry'
import {
  createTimelineMinimapItems,
  deriveTimelineMinimapItems,
  holdTimelineMinimapItems,
  markdownPlainText,
  resolveFinalAssistantTextForTurn,
  userMessagePreview,
} from './timeline-minimap-items'
import type { FlatTimelineRow } from './transcript-window'

const row = (message: Message): FlatTimelineRow => ({
  kind: 'message',
  key: message.id,
  message,
  staggerIndex: 0,
})
const user = (id: string, extra: object = {}) =>
  row({ id, role: 'user', content: `Ask ${id}`, createdAt: 0, ...extra })
const reply = (id: string, content = `Reply ${id}`) =>
  row({ id, role: 'assistant', content, stopReason: 'end', createdAt: 0 })

describe('the lines', () => {
  it('stay the same ones while a reply is written', () => {
    const itemsOf = createTimelineMinimapItems()
    const items = itemsOf([user('a'), reply('r', 'One')])
    expect(itemsOf([user('a'), reply('r', 'One word')])).toBe(items)
    for (const rows of [
      [user('a'), reply('r'), user('b')],
      [reply('older'), user('a'), reply('r')],
      [user('a', { content: 'Edited' }), reply('r')],
      [user('other'), reply('r')],
    ]) {
      const now = itemsOf(rows)
      expect(now).not.toBe(items)
      expect(now).toEqual(deriveTimelineMinimapItems(rows))
    }
  })

  it('has one for each message a person sent, at its row', () => {
    const items = deriveTimelineMinimapItems([
      user('a'),
      reply('r'),
      user('fired', { notification: true }),
      user('reaction', { reaction: true }),
      user('spawn', { spawn: true }),
      user('nudge', { validation: true }),
      user('b'),
    ])
    expect(items).toEqual([
      { id: 'a', rowIndex: 0, userText: 'Ask a' },
      { id: 'b', rowIndex: 6, userText: 'Ask b' },
    ])
  })

  it('names the files of a message without words', () => {
    const attachments = [{ id: 'f', name: 'plan.pdf', size: 1, type: 'x' }]
    const [item] = deriveTimelineMinimapItems([
      user('a', { content: ' ', attachments }),
    ])
    expect(item.userText).toBe('plan.pdf')
  })

  it('keeps the held lines when an older page lands on top', () => {
    const items = (ids: string) =>
      [...ids].map((id, rowIndex) => ({ id, rowIndex, userText: id }))
    const ids = (held: { first: string; last: string } | null, all: string) =>
      holdTimelineMinimapItems(items(all), held)
        .map((item) => `${item.id}${item.rowIndex}`)
        .join(' ')
    const held = { first: 'c', last: 'e' }
    expect(ids(held, 'cde')).toBe('c0 d1 e2')
    // The same lines, at their new rows; a message sent meanwhile waits too.
    expect(ids(held, 'abcdef')).toBe('c2 d3 e4')
    expect(ids(null, 'abc')).toBe('a0 b1 c2')
    expect(ids(held, 'xy')).toBe('x0 y1')
  })
})

describe('the rail', () => {
  it('is 8px a line until the pane is too low, and never under 64px', () => {
    expect(resolveTimelineMinimapHeight(11, 900)).toBe(80)
    expect(resolveTimelineMinimapHeight(400, 900)).toBe(664)
    expect(resolveTimelineMinimapHeight(400, 200)).toBe(64)
  })

  it.each([2, 9, 84, 134, 220, 3_000])(
    'keeps the strips of %i messages at least 5px apart',
    (count) => {
      const height = resolveTimelineMinimapHeight(count, 900)
      const marks = resolveTimelineMinimapMarkCount(count, height)
      expect(height / (marks - 1)).toBeGreaterThanOrEqual(5)
      const used = Array.from({ length: count }, (_, index) =>
        resolveTimelineMinimapMarkIndex(index, count, marks),
      )
      // Every strip stands for someone, in order, from the first to the last.
      expect([...new Set(used)]).toEqual(
        Array.from({ length: marks }, (_, index) => index),
      )
    },
  )

  it('reaches every message with the pointer, also where strips are shared', () => {
    const at = (pointerY: number) =>
      resolveTimelineMinimapIndexFromPointer({
        itemCount: 220,
        railTop: 100,
        railHeight: 664,
        pointerY,
      })
    const reached = new Set(
      Array.from({ length: 6_640 }, (_, tenth) => at(100 + tenth / 10)),
    )
    expect(reached.size).toBe(220)
    expect([at(0), at(100), at(764), at(2_000)]).toEqual([0, 0, 219, 219])
  })

  it.each([
    { gutter: 256, left: 32, width: 40 },
    { gutter: 48, left: 32, width: 16 },
    { gutter: 32, left: 0, width: 8 },
    { gutter: 24, left: 0, width: 8 },
    { gutter: 6, left: 0, width: 6 },
    { gutter: 0, left: 0, width: 0 },
    { gutter: -4, left: 0, width: 0 },
  ])('stays inside a $gutter px gutter', ({ gutter, left, width }) => {
    expect(resolveTimelineMinimapHitStrip(gutter)).toEqual({ left, width })
  })

  it('stays on show from 48px, with arrows as soon as they fit', () => {
    expect(resolveTimelineMinimapHasPersistentGutter(48)).toBe(true)
    expect(resolveTimelineMinimapHasPersistentGutter(47.9)).toBe(false)
    const arrows = (gutter: number) =>
      resolveTimelineMinimapNavigationInteractive(
        resolveTimelineMinimapHitStrip(gutter).width,
      )
    expect([arrows(45), arrows(46)]).toEqual([false, true])
  })
})

describe('what is in view', () => {
  /** Rows by height, seen through a pane of 500px. */
  const seen = (heights: readonly number[], scroll: number, inset = 0) =>
    resolveTimelineMinimapVisibleRange({
      startBuffered: -6,
      endBuffered: heights.length - 1,
      scroll: scroll + inset,
      scrollLength: 500 - inset,
      rowAtIndex: (index) => ({
        start: heights.slice(0, index).reduce((sum, h) => sum + h, 0),
        size: heights[index],
      }),
    })

  it('counts a row with any part on screen', () => {
    const heights = [100, 1_000, 100, 100]
    expect(seen(heights, 0)).toEqual({ start: 0, end: 1 })
    expect(seen(heights, 400)).toEqual({ start: 1, end: 1 })
    expect(seen(heights, 800)).toEqual({ start: 1, end: 3 })
    expect(seen(heights, 5_000)).toEqual({ start: null, end: null })
  })

  it('keeps a turn lit while only its reply is on screen', () => {
    // Turn rows 10..499, viewport inside the reply.
    expect(isTimelineMinimapTurnVisible(10, 500, 200, 210)).toBe(true)
    expect(isTimelineMinimapTurnVisible(500, undefined, 600, 610)).toBe(true)
    expect(isTimelineMinimapTurnVisible(500, undefined, 200, 210)).toBe(false)
    expect(isTimelineMinimapTurnVisible(10, 500, 500, 510)).toBe(false)
    expect(isTimelineMinimapTurnVisible(10, 500, null, null)).toBe(false)
  })

  it('takes the first message on screen as current, else the turn being read', () => {
    const current = (visibleStart: number | null, visibleEnd: number | null) =>
      resolveTimelineMinimapCurrentIndex({
        visibleStart,
        visibleEnd,
        rowIndices: [2, 10, 20],
      })
    expect(current(8, 25)).toBe(1)
    expect(current(12, 15)).toBe(1)
    expect(current(30, 40)).toBe(2)
    // Above the person's first message there is no turn yet.
    expect(current(0, 1)).toBeNull()
    expect(current(null, null)).toBeNull()
  })

  it('steps past two short messages in a row', () => {
    const heights = [88, 88, 88, 88, 3_000]
    /** The turns Next goes through, when the top `inset` px do not count. */
    const walk = (inset: number) => {
      const visited = [0]
      let scroll = 0
      while (visited.length < 4) {
        const range = seen(heights, scroll, inset)
        const current = resolveTimelineMinimapCurrentIndex({
          visibleStart: range.start,
          visibleEnd: range.end,
          rowIndices: [0, 1, 2, 3],
        })
        const next = (current ?? 0) + 1
        visited.push(next)
        scroll = next * 88 - TIMELINE_MINIMAP_TARGET_OFFSET
      }
      return visited
    }
    expect(walk(TIMELINE_MINIMAP_TARGET_OFFSET + 1)).toEqual([0, 1, 2, 3])
    // The message above still shows its last 24px: counted, it holds Next back.
    expect(walk(0)).toEqual([0, 1, 1, 1])
  })
})

describe('the preview', () => {
  it('shows the last thing said before the next message', () => {
    const rows = [
      user('a'),
      reply('first'),
      reply('last'),
      reply('blank', ' \n'),
      user('b'),
      reply('other'),
    ]
    expect(resolveFinalAssistantTextForTurn(rows, 0)).toBe('Reply last')
    expect(resolveFinalAssistantTextForTurn(rows, 4)).toBe('Reply other')
    expect(resolveFinalAssistantTextForTurn([user('a')], 0)).toBeNull()
  })

  it('reads a summary between calls as said, and a fired observer as no new turn', () => {
    const summary: FlatTimelineRow = {
      kind: 'summary',
      key: 's',
      message: (reply('s') as { message: AssistantMessage }).message,
      staggerIndex: 0,
    }
    const rows = [user('a'), summary, user('f', { notification: true })]
    expect(resolveFinalAssistantTextForTurn(rows, 0)).toBe('Reply s')
    expect(resolveFinalAssistantTextForTurn([...rows, reply('late')], 0)).toBe(
      'Reply late',
    )
  })

  it('is one line of text without markup or link targets', () => {
    expect(
      markdownPlainText(
        '# Plan\n\nRun **this** `cmd` and [math.ts](src/math.ts).\n\n- one\n- two',
      ),
    ).toBe('Plan Run this cmd and math.ts. one two')
    expect(markdownPlainText('- [x] Tests\n\n- [ ] Docs')).toBe(
      '[x] Tests [ ] Docs',
    )
    expect(markdownPlainText('| a | b |\n|---|---|\n| 1 | 2 |')).toBe('a b 1 2')
    // HTML is text in the chat.
    expect(markdownPlainText('Is <div class="x"> ok?')).toBe(
      'Is <div class="x"> ok?',
    )
  })

  it('names what a message mentions, as literal text', () => {
    expect(
      userMessagePreview(
        'Where do #file(/repo/src/__init__.py:3-9), @fn(math::add) and @kanban(id="6ac4") cover **this**?',
      ),
    ).toBe('Where do @__init__.py:3-9, math::add and @kanban cover this?')
    expect(userMessagePreview('')).toBeNull()
  })

  it('reads only the start of a long message, never half a character', () => {
    const long = `${'a'.repeat(1_499)}\u{1F600}${'b'.repeat(500_000)}`
    expect(userMessagePreview(long)).toBe('a'.repeat(1_499))
  })
})
