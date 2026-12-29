import { describe, expect, it } from 'vitest'
import {
  filterReplayedQueries,
  resolveReplayCarry,
} from './terminal-replay-filter'

const EMPTY = new Uint8Array(0)
const enc = (s: string) => new TextEncoder().encode(s)
const dec = (b: Uint8Array) => new TextDecoder().decode(b)

/** Run the whole input through in one call and return the written string. */
function filter(input: string): string {
  const { output, carry } = filterReplayedQueries(EMPTY, enc(input))
  expect(carry.length).toBe(0)
  return dec(output)
}

describe('filterReplayedQueries', () => {
  it('passes ordinary text and the visible sequences through untouched', () => {
    const visible = [
      'hello world\r\n',
      '\x1b[31mred\x1b[0m', // SGR colour
      '\x1b[2J\x1b[H', // clear + home
      '\x1b[?1049h\x1b[?25l', // alt screen + hide cursor
      '\x1b]0;my title\x07', // OSC 0 set window title
      '\x1b]2;another title\x1b\\', // OSC 2 set title, ST-terminated
      '\x1b]8;;https://example.com\x07link\x1b]8;;\x07', // OSC 8 hyperlink
      '\x1b]4;1;rgb:ffff/0000/0000\x07', // OSC 4 SET colour (no query)
      '\x1b]11;rgb:1e1e/1e1e/1e1e\x07', // OSC 11 SET background (no query)
      '\x1bP1;2;0q#0;2;0;0;0\x1b\\', // a sixel-ish DCS (ends in q but not $q/+q)
      '\x1b(B', // charset select
      '\x1b7\x1b8', // save/restore cursor
      '\x1b[8;24;80t', // CSI t resize (an action, not a report)
    ]
    for (const s of visible) expect(filter(s)).toBe(s)
  })

  it('drops cursor-position and device-status reports (DSR)', () => {
    expect(filter('a\x1b[6nb')).toBe('ab')
    expect(filter('\x1b[5n')).toBe('')
    expect(filter('\x1b[?6n')).toBe('') // DECXCPR
    expect(filter('x\x1b[?996ny')).toBe('xy') // colour-scheme query
  })

  it('drops device attributes (DA) in every form', () => {
    expect(filter('\x1b[c')).toBe('')
    expect(filter('\x1b[0c')).toBe('')
    expect(filter('\x1b[>c')).toBe('') // secondary
    expect(filter('\x1b[>0;1;0c')).toBe('')
    expect(filter('\x1b[=c')).toBe('') // tertiary
  })

  it('drops DECRQM, XTVERSION and the window-report ops', () => {
    expect(filter('\x1b[?2026$p')).toBe('') // DECRQM (private)
    expect(filter('\x1b[4$p')).toBe('') // DECRQM (ansi)
    expect(filter('\x1b[>q')).toBe('') // XTVERSION
    expect(filter('\x1b[14t')).toBe('') // report text-area size in pixels
    expect(filter('\x1b[18t')).toBe('') // report text-area size in chars
    expect(filter('\x1b[21t')).toBe('') // report window title
  })

  it('drops DECRQSS and XTGETTCAP (DCS requests)', () => {
    expect(filter('\x1bP$qm\x1b\\')).toBe('') // DECRQSS for SGR
    expect(filter('\x1bP$q"q\x1b\\')).toBe('') // DECRQSS for DECSCA
    expect(filter('\x1bP+q544e\x1b\\')).toBe('') // XTGETTCAP
  })

  it('drops OSC colour queries but keeps OSC colour sets', () => {
    expect(filter('\x1b]10;?\x07')).toBe('') // query foreground
    expect(filter('\x1b]11;?\x1b\\')).toBe('') // query background (ST)
    expect(filter('\x1b]12;?\x07')).toBe('') // query cursor
    expect(filter('\x1b]4;1;?\x07')).toBe('') // query palette entry 1
    // a set in the same run survives, the query between is gone
    expect(filter('\x1b]11;rgb:0/0/0\x07\x1b]11;?\x07')).toBe(
      '\x1b]11;rgb:0/0/0\x07',
    )
  })

  it('keeps the visible output around a query intact', () => {
    const input = '$ ls\r\n\x1b[6nfile.txt\r\n$ \x1b[?25h'
    expect(filter(input)).toBe('$ ls\r\nfile.txt\r\n$ \x1b[?25h')
  })

  it('recognises a sequence split across two writes via the carry', () => {
    const first = filterReplayedQueries(EMPTY, enc('abc\x1b[6'))
    expect(dec(first.output)).toBe('abc')
    expect(first.carry.length).toBeGreaterThan(0)
    const second = filterReplayedQueries(first.carry, enc('n def'))
    expect(dec(second.output)).toBe(' def')
    expect(second.carry.length).toBe(0)
  })

  it('splits an OSC query across writes without answering it', () => {
    const a = filterReplayedQueries(EMPTY, enc('x\x1b]11;'))
    expect(dec(a.output)).toBe('x')
    const b = filterReplayedQueries(a.carry, enc('?\x07y'))
    expect(dec(b.output)).toBe('y')
  })

  it('a bare trailing ESC is held, not dropped', () => {
    const a = filterReplayedQueries(EMPTY, enc('hi\x1b'))
    expect(dec(a.output)).toBe('hi')
    const b = filterReplayedQueries(a.carry, enc('[31mred'))
    expect(dec(b.output)).toBe('\x1b[31mred')
  })

  it('flushes an over-long unterminated carry instead of eating memory', () => {
    const huge = '\x1b]0;' + 'a'.repeat(5000) // OSC with no terminator
    const { output, carry } = filterReplayedQueries(EMPTY, enc(huge))
    expect(carry.length).toBe(0)
    expect(dec(output)).toBe(huge)
  })
})

describe('resolveReplayCarry — the replay/live boundary', () => {
  it('drops a query split across the last replayed frame and the first live one', () => {
    // Replay ends mid-query; the filter holds the unfinished `ESC [`.
    const end = filterReplayedQueries(EMPTY, enc('done\r\n\x1b['))
    expect(dec(end.output)).toBe('done\r\n')
    expect(end.carry.length).toBeGreaterThan(0)
    // The live stream brings the rest of the query: it must not be answered,
    // and the live text after it survives.
    const live = resolveReplayCarry(end.carry, enc('6n$ '))
    expect(dec(live.output)).toBe('$ ')
    expect(live.carry.length).toBe(0)
  })

  it('still answers a live query that follows the boundary query', () => {
    // The carried (replayed) query is dropped; a genuine live query right after
    // it passes through so the live program is answered.
    const { output, carry } = resolveReplayCarry(enc('\x1b['), enc('6n\x1b[6n'))
    expect(dec(output)).toBe('\x1b[6n')
    expect(carry.length).toBe(0)
  })

  it('keeps a visible sequence that was split across the boundary', () => {
    const { output } = resolveReplayCarry(enc('\x1b[1'), enc('m bold'))
    expect(dec(output)).toBe('\x1b[1m bold')
  })

  it('waits when the boundary sequence needs more than the first live write', () => {
    const a = resolveReplayCarry(enc('\x1b]11;'), enc('?'))
    expect(dec(a.output)).toBe('')
    expect(a.carry.length).toBeGreaterThan(0)
    const b = resolveReplayCarry(a.carry, enc('\x07live'))
    expect(dec(b.output)).toBe('live')
    expect(b.carry.length).toBe(0)
  })
})
