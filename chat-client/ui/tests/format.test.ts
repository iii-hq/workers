import { describe, expect, it } from 'vitest'
import { format, type Mark, markOfKey, marksAt, newLine, unmarked, type Written, withoutEmpty } from '../src/format'
import { parse } from '../src/parse'

/** `‹` and `›` stand where the selection begins and ends, `|` for a caret. */
function read(text: string): Written {
  const caret = text.indexOf('|')
  if (caret >= 0) return { text: text.replace('|', ''), from: caret, to: caret }
  const from = text.indexOf('‹')
  const to = text.indexOf('›') - 1
  return { text: text.replace(/[‹›]/g, ''), from, to }
}
const show = ({ text, from, to }: Written) =>
  from === to
    ? `${text.slice(0, from)}|${text.slice(from)}`
    : `${text.slice(0, from)}‹${text.slice(from, to)}›${text.slice(to)}`
const press = (text: string, mark: Mark) => show(format(read(text), mark))

describe('a mark', () => {
  it.each([
    ['bold', 'at ‹ten› we go', 'at **‹ten›** we go'],
    ['italic', 'at ‹ten› we go', 'at _‹ten›_ we go'],
    ['italic', 'un‹believ›able', 'un_‹believ›_able'],
    ['strike', '‹ten›', '~~‹ten›~~'],
    ['code', 'run ‹ls -l›', 'run `‹ls -l›`'],
    ['bold', 'at | we', 'at **|** we'],
    ['quote', 'one\n‹two\nthree›', 'one\n‹> two\n> three›'],
    ['quote', 'one|', '> one|'],
    ['list', '|', '- |'],
    ['list', '‹one\n\ntwo›', '‹- one\n\n- two›'],
    ['numbers', '‹one\ntwo›', '‹1. one\n2. two›'],
    ['link', 'the ‹notes› are', 'the [notes](‹https://›) are'],
    ['link', '|', '[|](https://)'],
  ] as [Mark, string, string][])('%s: %s', (mark, before, after) => {
    expect(press(before, mark)).toBe(after)
    // Pressed once more, it is as it was.
    if (mark !== 'link') expect(press(after, mark)).toBe(before)
  })

  it('takes a list for the other', () => {
    expect(press('‹- one\n- two›', 'numbers')).toBe('‹1. one\n2. two›')
    expect(press('1. on|e', 'list')).toBe('- on|e')
  })

  it('leaves the space beside the words outside, and each line has its own', () => {
    expect(press('‹ ten ›', 'bold')).toBe(' **‹ten›** ')
    expect(press('‹one\n\ntwo›', 'bold')).toBe('**‹one**\n\n**two›**')
  })

  it('is taken away with the caret anywhere in it', () => {
    expect(press('at **t|en** we', 'bold')).toBe('at t|en we')
    expect(press('‹**ten**›', 'bold')).toBe('‹ten›')
    expect(press('*t|en*', 'italic')).toBe('t|en')
    expect(press('the [no|tes](https://a.example) are', 'link')).toBe('the ‹notes› are')
  })

  it('goes into another', () => {
    expect(press('**‹ten›**', 'italic')).toBe('**_‹ten›_**')
    expect(press('**_‹ten›_**', 'italic')).toBe('**‹ten›**')
    expect(press('**_‹ten›_**', 'bold')).toBe('_‹ten›_')
  })

  it('makes a block of the lines, and lines of the block', () => {
    expect(press('one\n‹two\nthree›\nfour', 'block')).toBe('one\n```\n‹two\nthree›\n```\nfour')
    expect(press('```\ntw|o\n```', 'block')).toBe('tw|o')
    // Nothing was selected: the next letter must not wipe what is written.
    expect(press('one\ntw|o', 'block')).toBe('one\n```\ntw|o\n```')
    expect(press('|', 'block')).toBe('```\n|\n```')
    expect(press('```\n|', 'block')).toBe('|')
  })

  it.each([
    ['bold', 'at **ten|**', 'at **ten**|'],
    ['italic', 'at _ten|_ we', 'at _ten_| we'],
    ['strike', '~~ten|~~', '~~ten~~|'],
    ['code', 'run `ls|`', 'run `ls`|'],
    // The space that was typed before the press is not marked.
    ['bold', '**ten |**', '**ten** |'],
    ['bold', '** ten|**', ' **ten**|'],
    ['bold', '**one** and **two|**', '**one** and **two**|'],
    // Out of one, still in the other.
    ['bold', '**_ten|_**', '**_ten_**_|_'],
    ['italic', '**_ten|_**', '**_ten_|**'],
    ['italic', '**_ten_**_|_', '**_ten_**|'],
    ['italic', 'a_name _so|_', 'a_name _so_|'],
    // Nothing was written: it goes.
    ['bold', 'at **|** we', 'at | we'],
    ['bold', '** |**', ' |'],
    ['bold', '**_|_**', '_|_'],
    ['italic', 'un_|_able', 'un|able'],
    // The caret is not at the end of it.
    ['bold', '**one** |**two**', '**one** **|****two**'],
    ['bold', '**|ten**', '|ten'],
    ['strike', '~t|en~', 't|en'],
  ] as [Mark, string, string][])('pressed again after writing, %s: %s', (mark, before, after) => {
    expect(press(before, mark)).toBe(after)
  })

  it('that nothing was written in does not go out', () => {
    const sent = (text: string) => withoutEmpty(read(text))
    expect(sent('**_ten_**_|_')).toBe('**_ten_**')
    expect(sent('**_|_**')).toBe('')
    expect(sent('at **ten|**')).toBe('at **ten**')
    expect(sent('```\n|\n```')).toBe('```\n\n```')
    expect(sent('```|```')).toBe('``````')
    expect(sent('a ** b|')).toBe('a ** b')
  })

  it('that nothing was written in goes whole with Backspace', () => {
    const back = (text: string) => {
      const less = unmarked(read(text))
      return less && show(less)
    }
    expect(back('at **|** we')).toBe('at | we')
    expect(back('**_|_**')).toBe('**|**')
    for (const text of ['**ten|**', '**|', '```\n|\n```', '```|```', '‹**›']) expect(back(text)).toBeNull()
  })

  it('is read by the page as what it is', () => {
    const names = { people: new Map<string, string>(), channels: new Set<string>(), emoji: new Set<string>() }
    const kinds = (text: string) =>
      parse(text, names).map((b) => (b.is === 'text' ? b.children.map((c) => c.is) : b.is))
    for (const [mark, is] of [
      ['bold', ['strong']],
      ['italic', ['em']],
      ['strike', ['del']],
      ['code', ['code']],
      ['quote', 'quote'],
      ['list', 'list'],
      ['numbers', 'list'],
      ['block', 'code'],
    ] as [Mark, unknown][]) {
      expect(kinds(format(read('‹Olá, ação›'), mark).text)).toEqual([is])
    }
  })
})

describe('the buttons that are pressed', () => {
  const on = (text: string) => [...marksAt(read(text))].join(' ')
  it.each([
    ['at **t|en**', 'bold'],
    ['at **ten** |we', ''],
    ['at **ten**|', ''],
    // While it is written: with nothing in it yet, and after each space.
    ['at **|**', 'bold'],
    ['**one |**', 'bold'],
    ['**_one |_**', 'bold italic'],
    ['~~t|en~~ ~x~', 'strike'],
    ['**_t|en_**', 'bold italic'],
    ['**ten** and **el|even**', 'bold'],
    ['`a b| c`', 'code'],
    ['> - o|ne', 'quote'],
    ['‹- one\n- two›', 'list'],
    ['‹- one\ntwo›', ''],
    ['```\n**t|en**\n```', 'block'],
    ['```\na\n```\nb|', ''],
    ['2 * 3 * |4', ''],
    ['snake_|case_name', ''],
  ])('%j', (text, expected) => {
    expect(on(text)).toBe(expected)
  })
})

describe('a new line', () => {
  const enter = (text: string) => {
    const next = newLine(read(text))
    return next && show(next)
  }
  it('goes on with a list or a quote, and ends it when nothing was written', () => {
    expect(enter('- one|')).toBe('- one\n- |')
    expect(enter('9. one| two')).toBe('9. one\n10. | two')
    expect(enter('  - one|')).toBe('  - one\n  - |')
    expect(enter('- one\n- |')).toBe('- one\n|')
    expect(enter('> one|')).toBe('> one\n> |')
    expect(enter('> one\n> |')).toBe('> one\n|')
    for (const text of ['one|', '|- one', '```\n- one|', '‹- one›']) expect(enter(text)).toBeNull()
  })
})

it('knows the keys on every keyboard', () => {
  const key = (code: string, key: string, shiftKey = true) => markOfKey({ code, key, shiftKey })
  expect(key('KeyB', 'b', false)).toBe('bold')
  expect(key('KeyI', 'I', false)).toBe('italic')
  expect(key('KeyX', 'X')).toBe('strike')
  expect(key('KeyC', 'C')).toBe('code')
  expect([key('Digit9', '('), key('Digit8', '*'), key('Digit7', '/')]).toEqual(['quote', 'list', 'numbers'])
  expect(key('KeyB', 'B')).toBeNull()
  expect(key('KeyC', 'c', false)).toBeNull()
})
