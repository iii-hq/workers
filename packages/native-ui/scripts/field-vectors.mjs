/**
 * vectors/field.json (gen-vectors.mjs says what each list holds): `field` of catalogue 13. Each case says what comes in and,
 * written by hand, what must come out; the rules as src/field.mjs has them must find the same, or nothing is written.
 */
import { isDeepStrictEqual } from 'node:util'
import {
  changeOf,
  clipIs,
  Field,
  fit,
  keyDoes,
  LOOKS,
  MAX_CHARS,
  moved,
  placeIn,
  runsIn,
  sizeOf,
} from '../src/field.mjs'

/** [name, text, a place in it, the place that is] */
const PLACES = [
  ['where it is', 'hello', 2, 2],
  ['the end', 'hello', 5, 5],
  ['past the end', 'hello', 9, 5],
  ['before the start', 'hello', -1, 0],
  ['an empty text', '', 3, 0],
  ['before a pair', 'a😀b', 1, 1],
  ['in the middle of a pair', 'a😀b', 2, 1],
  ['after a pair', 'a😀b', 3, 3],
  ['between the parts of a family, which are pairs of their own', '👩‍👧', 3, 3],
]

/** [name, before, after, where it begins, how many went, what came]; a change of null: they are the same. */
const CHANGES = [
  ['nothing', 'same', 'same', null],
  ['a letter at the end', 'hell', 'hello', 4, 0, 'o'],
  ['a letter at the start', 'ello', 'hello', 0, 0, 'h'],
  ['a letter in the middle', 'helo', 'hello', 3, 0, 'l'],
  ['the first text', '', 'hello', 0, 0, 'hello'],
  ['all of it goes', 'hello', '', 0, 5, ''],
  ['a letter goes', 'hello', 'helo', 3, 1, ''],
  ['a name in the place of what was typed of it', 'ask @bi about it', 'ask @Bia about it', 5, 2, 'Bia'],
  ['a name that is typed right goes on', 'ask @Bi about it', 'ask @Bia about it', 7, 0, 'a'],
  ['the same letter again: the last one is the new one', 'aa', 'aaa', 2, 0, 'a'],
  ['one of three alike goes: the last one', 'aaa', 'aa', 2, 1, ''],
  ['the end is not counted twice', 'abab', 'ab', 2, 2, ''],
  ['a corrected word', 'teh cat', 'the cat', 1, 2, 'he'],
  ['another text', 'one', 'two', 0, 3, 'two'],
  ['an emoji for another with the same first half', 'a😀b', 'a😁b', 1, 2, '😁'],
  ['an emoji for another with the same second half', '\u{1f600}', '\u{1fa00}', 0, 2, '\u{1fa00}'],
  ['an emoji after one alike', '😀', '😀😀', 2, 0, '😀'],
  ['an emoji goes', 'a😀', 'a', 1, 2, ''],
  ['a line', 'one\ntwo', 'one\n\ntwo', 4, 0, '\n'],
]

const strong = (from, to) => [from, to, 'strong']

/** [name, the text, the text after, the runs, the runs after] */
const MOVES = [
  ['typed before', 'ask Bia', 'to ask Bia', [strong(4, 7)], [strong(7, 10)]],
  ['typed right before is not in it', 'ask Bia', 'ask xBia', [strong(4, 7)], [strong(5, 8)]],
  ['gone before', 'ask Bia', 'k Bia', [strong(4, 7)], [strong(2, 5)]],
  ['typed after', 'a bold word', 'a bold word!', [strong(2, 6)], [strong(2, 6)]],
  ['typed right after is in it', 'a bold', 'a bolder', [strong(2, 6)], [strong(2, 8)]],
  ...['em', 'strike', 'code', 'link', 'quote'].map((look) => [
    `typed right after ${look} is in it`,
    '> all',
    '> all of it',
    [[2, 5, look]],
    [[2, 11, look]],
  ]),
  ['typed right after a name is not in it', '@Bia', '@Bia,', [[0, 4, 'name']], [[0, 4, 'name']]],
  ['typed right after a mark is not in it', '**', '**b', [[0, 2, 'mark']], [[0, 2, 'mark']]],
  ['typed inside a name is in it', '@Bia', '@Bixa', [[0, 4, 'name']], [[0, 5, 'name']]],
  ['typed inside', 'a bold', 'a boxld', [strong(2, 6)], [strong(2, 7)]],
  ['a word inside corrected', 'a bold wrod it', 'a bold word it', [strong(2, 14)], [strong(2, 14)]],
  ['a letter of its end goes', 'a bold', 'a bol', [strong(2, 6)], [strong(2, 5)]],
  ['a letter of its start goes', 'a bold', 'a old', [strong(2, 6)], [strong(2, 5)]],
  ['all of it goes', 'a bold one', 'a  one', [strong(2, 6)], []],
  ['all of it is written over', 'a bold one', 'a new one', [strong(2, 6)], [strong(2, 5)]],
  ['its start and what is before go', 'one bold', 'ld', [strong(4, 8)], [strong(0, 2)]],
  ['its end and what is after go', 'bold one', 'boe', [strong(0, 4)], [strong(0, 2)]],
  ['its start and what is before are written over', 'one bold', 'XYld', [strong(4, 8)], [strong(2, 4)]],
  ['its end and what is after are written over', 'bold one', 'boXYe', [strong(0, 4)], [strong(0, 2)]],
  ['it and more go', 'one bold two', 'o', [strong(4, 8)], []],
  ['it and more are written over', 'one bold two', 'oXYo', [strong(4, 8)], []],
  ['what is right after it is written over', 'bold one', 'boldly', [strong(0, 4)], [strong(0, 4)]],
  ['everything goes', 'bold', '', [strong(0, 4)], []],
  [
    'several, over each other and side by side',
    '**a** @Bia',
    '**ab** @Bia',
    [
      [0, 2, 'mark'],
      [0, 5, 'strong'],
      [3, 5, 'mark'],
      [6, 10, 'name'],
    ],
    [
      [0, 2, 'mark'],
      [0, 6, 'strong'],
      [4, 6, 'mark'],
      [7, 11, 'name'],
    ],
  ],
  ['an emoji is two', '@Bia', '😀@Bia', [[0, 4, 'name']], [[2, 6, 'name']]],
]

/** [name, text, the runs as they came, the runs drawn] */
const RUNS = [
  [
    'as they came',
    '**b** @Bia',
    [
      [0, 2, 0],
      [2, 3, 1],
      [3, 5, 0],
      [6, 10, 6],
    ],
    [
      [0, 2, 'mark'],
      [2, 3, 'strong'],
      [3, 5, 'mark'],
      [6, 10, 'name'],
    ],
  ],
  ['past the end is cut', 'bold', [[2, 9, 1]], [[2, 4, 'strong']]],
  ['all of it past the end', 'bold', [[4, 9, 1]], []],
  ['before the start is cut', 'bold', [[-3, 2, 1]], [[0, 2, 'strong']]],
  ['empty', 'bold', [[2, 2, 1]], []],
  ['turned around', 'bold', [[3, 1, 1]], []],
  [
    'no whole numbers',
    'bold',
    [
      [0.5, 2, 1],
      ['0', 2, 1],
      [0, 2, 1],
    ],
    [[0, 2, 'strong']],
  ],
  [
    'a look nobody here knows',
    'bold',
    [
      [0, 2, 8],
      [0, 2, -1],
      [2, 4, 2],
    ],
    [[2, 4, 'em']],
  ],
  ['from the middle of an emoji', 'a😀b', [[2, 4, 1]], [[1, 4, 'strong']]],
  ['up to the middle of an emoji', 'a😀b', [[0, 2, 1]], [[0, 1, 'strong']]],
  ['half an emoji', '😀', [[0, 1, 1]], []],
  ['no list', 'bold', null, []],
  ['an empty text', '', [[0, 4, 1]], []],
]

/** [name, how many lines the text takes, how the field is, how tall it is, whether it scrolls] */
const PAD = [14, 8]
const SIZES = [
  ['at rest', 1, { padding: PAD }, 46, false],
  ['no text takes one line', 0, { padding: PAD }, 46, false],
  ['two', 2, { padding: PAD }, 70, false],
  ['the last that fits', 8, { padding: PAD }, 214, false],
  ['one more scrolls', 9, { padding: PAD }, 214, true],
  ['far more', 400, { padding: PAD }, 214, true],
  ['no padding', 3, {}, 72, false],
  ['a most of its own', 5, { maxLines: 3, padding: PAD }, 94, true],
  ['one line at most', 2, { maxLines: 1 }, 24, true],
  ['a most of nothing is one line', 2, { maxLines: 0 }, 24, true],
  ['a most of too many', 50, { maxLines: 400 }, 960, true],
  ['larger text', 2, { padding: PAD, scale: 1.5 }, 94, false],
  ['larger text that scrolls', 12, { padding: PAD, scale: 1.5 }, 310, true],
]

const CHOOSING = ['arrowup', 'arrowdown', 'enter', 'tab', 'escape']
/** [name, the key, the field, what it does]. The field hears its keys and its submit unless it says not. */
const KEYS = [
  ['Enter', { key: 'enter' }, {}, 'send'],
  ['Enter held down', { key: 'enter', repeat: true }, {}, 'none'],
  ['Shift and Enter', { key: 'enter', shift: true }, {}, 'line'],
  ['Shift and Enter held down', { key: 'enter', shift: true, repeat: true }, {}, 'line'],
  ['Alt and Enter', { key: 'enter', alt: true }, {}, 'line'],
  ['Cmd or Ctrl and Enter', { key: 'enter', mod: true }, {}, 'send'],
  ['Enter where nothing hears submit', { key: 'enter' }, { sends: false }, 'line'],
  ['Return on the screen', { key: 'enter', screen: true }, {}, 'line'],
  ['Return on the screen with a list open', { key: 'enter', screen: true }, { keys: CHOOSING }, 'line'],
  ['Enter that ends a composing', { key: 'enter', composing: true }, {}, 'system'],
  ['Enter that ends a composing, a list open', { key: 'enter', composing: true }, { keys: CHOOSING }, 'system'],
  ['Enter with a list open', { key: 'enter' }, { keys: CHOOSING }, 'key'],
  ['Enter held down with a list open', { key: 'enter', repeat: true }, { keys: CHOOSING }, 'none'],
  ['Cmd or Ctrl and Enter with a list open', { key: 'enter', mod: true }, { keys: CHOOSING }, 'key'],
  ['Shift and Enter with a list open', { key: 'enter', shift: true }, { keys: CHOOSING }, 'line'],
  ['Enter with a list open, nothing hears submit', { key: 'enter' }, { keys: CHOOSING, sends: false }, 'key'],
  ['Enter with keys that nobody hears', { key: 'enter' }, { keys: CHOOSING, hears: false }, 'send'],
  ['Enter that is none of the keys', { key: 'enter' }, { keys: ['arrowup'] }, 'send'],
  ['an arrow', { key: 'arrowup' }, {}, 'system'],
  ['an arrow with a list open', { key: 'arrowup' }, { keys: CHOOSING }, 'key'],
  ['an arrow held down', { key: 'arrowdown', repeat: true }, { keys: CHOOSING }, 'key'],
  ['an arrow with Shift selects', { key: 'arrowdown', shift: true }, { keys: CHOOSING }, 'system'],
  ['an arrow with Cmd or Ctrl', { key: 'arrowdown', mod: true }, { keys: CHOOSING }, 'system'],
  ['an arrow with Alt', { key: 'arrowdown', alt: true }, { keys: CHOOSING }, 'system'],
  ['an arrow alone among the keys', { key: 'arrowup' }, { keys: ['arrowup'] }, 'key'],
  ['the other arrow then', { key: 'arrowdown' }, { keys: ['arrowup'] }, 'system'],
  ['an arrow while something is composed', { key: 'arrowdown', composing: true }, { keys: CHOOSING }, 'system'],
  ['Tab', { key: 'tab' }, {}, 'system'],
  ['Tab with a list open', { key: 'tab' }, { keys: CHOOSING }, 'key'],
  ['Shift and Tab with a list open', { key: 'tab', shift: true }, { keys: CHOOSING }, 'system'],
  ['Tab held down', { key: 'tab', repeat: true }, { keys: CHOOSING }, 'none'],
  ['Escape', { key: 'escape' }, {}, 'system'],
  ['Escape with a list open', { key: 'escape' }, { keys: CHOOSING }, 'key'],
  ['Escape held down', { key: 'escape', repeat: true }, { keys: CHOOSING }, 'none'],
  ['a name that is no key of these', { key: 'arrowleft' }, { keys: ['arrowleft'] }, 'system'],
]

const files = (...names) => names.map((name) => ({ name }))
/** [name, what is on the clipboard or dragged, whether it is a drop, what it is where the field takes files, and where it doesn't] */
const CLIPS = [
  ['a text', { text: 'hello' }, false, 'text', 'text'],
  ['a file', { files: files('a.pdf') }, false, 'files', 'none'],
  ['a picture that has no name', { files: files(null) }, false, 'files', 'none'],
  ['nothing', {}, false, 'none', 'none'],
  [
    'words of a document, with a picture of them',
    { text: 'Prices\t2026', files: files('image.png') },
    false,
    'text',
    'text',
  ],
  ['a file with its name', { text: 'a.pdf', files: files('a.pdf') }, false, 'files', 'text'],
  ['two files with their names', { text: 'a.pdf\rb.png', files: files('a.pdf', 'b.png') }, false, 'files', 'text'],
  ['a file with its path', { text: '/home/ana/a.pdf\n', files: files('a.pdf') }, false, 'files', 'text'],
  ['a file with its path on Windows', { text: 'C:\\ana\\a.pdf', files: files('a.pdf') }, false, 'files', 'text'],
  ['a file with a word about it', { text: 'see a.pdf', files: files('a.pdf') }, false, 'text', 'text'],
  ['one name of two is another word', { text: 'a.pdf\nb', files: files('a.pdf', 'b.png') }, false, 'text', 'text'],
  ['a file dropped', { files: files('a.pdf') }, true, 'files', 'none'],
  ['a file dropped with words', { text: 'Prices', files: files('a.pdf') }, true, 'files', 'text'],
  ['words dropped', { text: 'Prices' }, true, 'text', 'text'],
]

/** [name, how long the text is, how much of it is selected, what comes, what is taken of it] */
const FITS = [
  ['all of it', 0, 0, 'hello', 'hello'],
  ['up to the last', MAX_CHARS - 5, 0, 'hello', 'hello'],
  ['its beginning', MAX_CHARS - 3, 0, 'hello', 'hel'],
  ['none', MAX_CHARS, 0, 'hello', ''],
  ['what is selected makes room', MAX_CHARS, 2, 'hello', 'he'],
  ['an emoji whole or not at all', MAX_CHARS - 1, 0, '😀', ''],
  ['up to the emoji that does not fit', MAX_CHARS - 2, 0, 'a😀', 'a'],
]

const NAME = [[4, 7, 6]]
/**
 * [name, [step, what the host says ([count, text, caret], null: nothing) or whether it lands, the text, the caret, the runs drawn]...]
 */
const STORIES = [
  [
    'a word is typed, sent and cleared',
    [{ type: 'h' }, [1, 'h', [1, 1]], 'h', [1, 1], []],
    [{ type: 'i' }, [2, 'hi', [2, 2]], 'hi', [2, 2], []],
    [{ write: ['', 2] }, true, '', [0, 0], []],
    [{ type: 'o' }, [3, 'o', [1, 1]], 'o', [1, 1], []],
  ],
  [
    'a write that is late is dropped',
    [{ type: 'a' }, [1, 'a', [1, 1]], 'a', [1, 1], []],
    [{ type: 'b' }, [2, 'ab', [2, 2]], 'ab', [2, 2], []],
    [{ write: ['A', 1] }, false, 'ab', [2, 2], []],
    [{ write: ['AB', 2] }, true, 'AB', [2, 2], []],
  ],
  [
    'a name is finished in the middle of a sentence',
    [{ write: ['ask @bi about it', 0] }, true, 'ask @bi about it', [16, 16], []],
    [{ select: [7, 7] }, [0, 'ask @bi about it', [7, 7]], 'ask @bi about it', [7, 7], []],
    [{ write: ['ask @Bia about it', 0, [9, 9]] }, true, 'ask @Bia about it', [9, 9], []],
    [{ look: [[[4, 8, 6]], 0] }, true, 'ask @Bia about it', [9, 9], [[4, 8, 'name']]],
    [{ type: 'x' }, [1, 'ask @Bia xabout it', [10, 10]], 'ask @Bia xabout it', [10, 10], [[4, 8, 'name']]],
  ],
  [
    'the runs go along until the next look',
    [{ type: 'ask Bia' }, [1, 'ask Bia', [7, 7]], 'ask Bia', [7, 7], []],
    [{ look: [NAME, 1] }, true, 'ask Bia', [7, 7], [[4, 7, 'name']]],
    [{ select: [0, 0] }, [1, 'ask Bia', [0, 0]], 'ask Bia', [0, 0], [[4, 7, 'name']]],
    [{ type: 'to ' }, [2, 'to ask Bia', [3, 3]], 'to ask Bia', [3, 3], [[7, 10, 'name']]],
    [{ look: [NAME, 1] }, false, 'to ask Bia', [3, 3], [[7, 10, 'name']]],
    [{ look: [[[7, 10, 6]], 2] }, true, 'to ask Bia', [3, 3], [[7, 10, 'name']]],
    [{ look: null }, true, 'to ask Bia', [3, 3], []],
  ],
  [
    'a write moves the runs too',
    [{ write: ['ask Bia', 0] }, true, 'ask Bia', [7, 7], []],
    [{ look: [NAME, 0] }, true, 'ask Bia', [7, 7], [[4, 7, 'name']]],
    [{ write: ['please ask Bia', 0, [0, 6]] }, true, 'please ask Bia', [0, 6], [[11, 14, 'name']]],
  ],
  [
    'what is selected is written over',
    [{ type: 'one two' }, [1, 'one two', [7, 7]], 'one two', [7, 7], []],
    [{ select: [4, 7] }, [1, 'one two', [4, 7]], 'one two', [4, 7], []],
    [{ select: [4, 7] }, null, 'one two', [4, 7], []],
    [{ type: 'six' }, [2, 'one six', [7, 7]], 'one six', [7, 7], []],
    [{ edit: ['one ', [4, 4]] }, [3, 'one ', [4, 4]], 'one ', [4, 4], []],
  ],
  [
    'a word is composed, and a look comes meanwhile',
    [{ compose: 'に' }, [1, 'に', [1, 1]], 'に', [1, 1], []],
    [{ look: [[[0, 1, 1]], 1] }, true, 'に', [1, 1], [[0, 1, 'strong']]],
    [{ compose: 'にほ' }, [2, 'にほ', [2, 2]], 'にほ', [2, 2], [[0, 2, 'strong']]],
    [{ composed: '日本' }, [3, '日本', [2, 2]], '日本', [2, 2], [[0, 2, 'strong']]],
    [{ write: ['', 3] }, true, '', [0, 0], []],
  ],
  [
    'a write while something is composed is dropped, and the host says what is there at the end',
    [{ type: 'ask ' }, [1, 'ask ', [4, 4]], 'ask ', [4, 4], []],
    [{ compose: 'bi' }, [2, 'ask bi', [6, 6]], 'ask bi', [6, 6], []],
    [{ write: ['ask Bia', 2] }, false, 'ask bi', [6, 6], []],
    [{ look: [NAME, 2] }, false, 'ask bi', [6, 6], []],
    [{ composed: true }, [2, 'ask bi', [6, 6]], 'ask bi', [6, 6], []],
    [{ write: ['ask Bia', 2] }, true, 'ask Bia', [7, 7], []],
    [{ look: [NAME, 2] }, true, 'ask Bia', [7, 7], [[4, 7, 'name']]],
  ],
  [
    'a composing that ends with nothing dropped and nothing changed says nothing',
    [{ compose: 'bi' }, [1, 'bi', [2, 2]], 'bi', [2, 2], []],
    [{ composed: true }, null, 'bi', [2, 2], []],
  ],
  [
    'an emoji is two, and the caret never stands in it',
    [{ type: '😀' }, [1, '😀', [2, 2]], '😀', [2, 2], []],
    [{ select: [1, 1] }, [1, '😀', [0, 0]], '😀', [0, 0], []],
    [{ write: ['😀!', 1, [1, 1]] }, true, '😀!', [0, 0], []],
    [{ write: ['😀', 1, [9, 9]] }, true, '😀', [2, 2], []],
  ],
]

/** The rules find what the case says, or this stops: one of the two is wrong. */
function same(list, name, found, said) {
  if (isDeepStrictEqual(found, said)) return
  throw new Error(`field.json › ${list} › ${name}: ${JSON.stringify(found)}, and the case says ${JSON.stringify(said)}`)
}

const named = (runs) => runs.map(([from, to, look]) => [from, to, LOOKS[look]])
const wire = (runs) => runs.map(([from, to, look]) => [from, to, LOOKS.indexOf(look)])

/** What a step does to a field: what it says or whether it landed. */
function take(field, step) {
  const [[how, value]] = Object.entries(step)
  if (how === 'write' || how === 'look') return field[how](value)
  const said =
    how === 'type' || how === 'compose'
      ? field[how](value)
      : how === 'composed'
        ? field.composed(value === true ? undefined : value)
        : field[how](...value)
  return said && [said.count, said.text, said.caret]
}

export function fieldVectors({ unique }) {
  const places = unique(PLACES).map(([name, text, at, place]) => {
    same('places', name, placeIn(text, at), place)
    return { name, text, at, place }
  })
  const changes = unique(CHANGES).map(([name, before, after, at, gone, come]) => {
    const change = at === null ? null : { at, gone, come }
    same('changes', name, changeOf(before, after), change)
    return { name, before, after, change }
  })
  const moves = unique(MOVES).map(([name, text, after, runs, left]) => {
    same('moves', name, named(moved(wire(runs), changeOf(text, after))), left)
    return { name, text, after, runs, moved: left }
  })
  const looks = unique(RUNS).map(([name, text, runs, drawn]) => {
    same('looks', name, named(runsIn(text, runs)), drawn)
    return { name, text, runs, drawn }
  })
  const sizes = unique(SIZES).map(([name, lines, how, height, scrolls]) => {
    same('sizes', name, sizeOf(lines, how), { height, scrolls })
    return { name, lines, ...how, height, scrolls }
  })
  const keys = unique(KEYS).map(([name, press, { keys = [], hears = true, sends = true }, does]) => {
    same('keys', name, keyDoes(press, { keys, hears, sends }), does)
    return { name, ...press, field: { keys, hears, sends }, does }
  })
  const clips = unique(CLIPS).map(([name, clip, drop, taking, not]) => {
    same(
      'clips',
      name,
      [true, false].map((takes) => clipIs(clip, { takes, drop })),
      [taking, not],
    )
    return { name, ...clip, drop, takes: taking, takesNone: not }
  })
  const fits = unique(FITS).map(([name, length, selected, comes, taken]) => {
    same('fits', name, fit(comes, MAX_CHARS - (length - selected)), taken)
    return { name, length, selected, comes, taken }
  })
  const stories = unique(STORIES).map(([name, ...told]) => {
    const field = new Field()
    const steps = told.map(([step, answer, text, caret, runs], i) => {
      same('stories', `${name}, step ${i}`, take(field, step), answer)
      same('stories', `${name}, after step ${i}`, [field.text, field.caret, named(field.runs)], [text, caret, runs])
      return { ...step, ...(typeof answer === 'boolean' ? { lands: answer } : { says: answer }), text, caret, runs }
    })
    return { name, steps }
  })
  return { places, changes, moves, looks, sizes, keys, clips, fits, stories }
}
