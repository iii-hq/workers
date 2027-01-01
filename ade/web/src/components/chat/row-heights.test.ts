import { describe, expect, it } from 'vitest'
import type { Message } from '@/types/chat'
import { createRowHeights, guessTextHeight, type RowPlace } from './row-heights'
import type { FlatTimelineRow } from './transcript-window'

const WIDTH = 736
const reply = (key: string, letters: number): FlatTimelineRow => ({
  kind: 'message',
  key,
  message: {
    id: key,
    role: 'assistant',
    content: 'x'.repeat(letters),
    stopReason: 'end',
    createdAt: 0,
  } as Message,
  staggerIndex: 0,
})

describe('guessTextHeight', () => {
  it('grows with the text, and more in a narrow column', () => {
    const text = 'word '.repeat(400)
    expect(guessTextHeight(text, WIDTH)).toBeGreaterThan(
      guessTextHeight('word', WIDTH) * 10,
    )
    expect(guessTextHeight(text, 320)).toBeGreaterThan(
      guessTextHeight(text, WIDTH) * 2,
    )
  })

  it('has lower lines for code, which wrap too, and not for what follows', () => {
    const long = 'y'.repeat(2_000)
    const lines = 'y\n'.repeat(40)
    const code = (text: string) =>
      guessTextHeight(`\`\`\`\n${text}\n\`\`\``, WIDTH)
    expect(code(lines)).toBeLessThan(guessTextHeight(lines, WIDTH))
    expect(code(long)).toBeGreaterThan(code('y') * 4)
    expect(
      guessTextHeight(`\`\`\`\na\n\`\`\`\n${long}`, WIDTH),
    ).toBeGreaterThan(guessTextHeight(long, WIDTH))
  })
})

describe('first heights of rows', () => {
  it('guesses a question that folds by what it shows', () => {
    const asks = (content: string): FlatTimelineRow => {
      const row = reply('q', 1)
      if (row.kind !== 'message') throw new Error('no message')
      return {
        ...row,
        message: { id: 'q', role: 'user', content, createdAt: 0 },
      }
    }
    const lines = (count: number) =>
      createRowHeights().guess(asks('line\n'.repeat(count)))
    expect(lines(200)).toBe(lines(20))
    expect(lines(14)).toBeGreaterThan(lines(4))
  })

  it('guesses a reply by where it stands: no footer inside a turn, closer to its calls', () => {
    const guess = (place?: RowPlace) =>
      createRowHeights().guess(reply('a', 40), place)
    const thought: FlatTimelineRow = {
      kind: 'message',
      key: 't',
      message: {
        id: 't',
        role: 'thought',
        content: 'x',
        durationMs: 0,
        createdAt: 0,
      },
      staggerIndex: 0,
    }
    expect(guess() - guess({ midTurn: true })).toBe(32)
    expect(guess() - guess({ above: thought })).toBe(6)
  })

  it('guesses an answer of 200,000 characters far higher than a short one', () => {
    const heights = createRowHeights()
    expect(heights.guess(reply('long', 200_000))).toBeGreaterThan(40_000)
    expect(heights.guess(reply('short', 40))).toBeLessThan(150)
  })

  it('learns from drawn rows of the same kind, and says so once asked again', () => {
    const heights = createRowHeights()
    const row = reply('a', 4_000)
    const before = heights.guess(row)
    heights.learn(reply('drawn', 4_000), before * 2, WIDTH)
    // Not on its own: the rows below would move under the reader.
    expect(heights.guess(row)).toBe(before)
    heights.forget()
    const after = heights.guess(row)
    expect(after).toBeGreaterThan(before * 1.2)
    // The more rows say so, the more it counts.
    for (let i = 0; i < 20; i++)
      heights.learn(reply(`more${i}`, 4_000), before * 2, WIDTH)
    heights.forget()
    expect(heights.guess(row)).toBeGreaterThan(before * 1.8)
  })

  it('takes little from the few rows a chat opens with', () => {
    const heights = createRowHeights()
    const row = reply('a', 400)
    const before = heights.guess(row)
    heights.learn(reply('drawn', 400), before * 0.8, WIDTH)
    heights.forget()
    expect(heights.guess(row)).toBeGreaterThan(before * 0.97)
  })

  /* T3 Code's list took the average per kind: one reply 40,000px high lifted
     the guess for every other one (pingdotgg/t3code#21269). */
  it('is not thrown off by one huge row', () => {
    const heights = createRowHeights()
    const huge = reply('huge', 200_000)
    const guess = heights.guess(huge)
    for (let i = 0; i < 10; i++) {
      const row = reply(`r${i}`, 500)
      heights.learn(row, heights.guess(row), WIDTH)
    }
    heights.learn(huge, guess * 1.5, WIDTH)
    const short = heights.guess(reply('short', 500))
    expect(short / createRowHeights().guess(reply('short', 500))).toBeLessThan(
      1.35,
    )
  })

  it('ignores a row that is nothing like its text', () => {
    const heights = createRowHeights()
    const guess = createRowHeights().guess(reply('a', 40))
    heights.learn(reply('picture', 1), guess * 20, WIDTH)
    expect(heights.guess(reply('a', 40))).toBe(guess)
  })
})
