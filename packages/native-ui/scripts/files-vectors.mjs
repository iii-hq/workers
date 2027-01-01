/**
 * vectors/files.json (gen-vectors.mjs says what each list holds): media.files and media.pieces of catalogue 11. Each case
 * says what comes in and, written by hand, what must come out; the rules as the test host has them (src/testing/person-files.mjs)
 * must find the same, or nothing is written.
 */
import { isDeepStrictEqual } from 'node:util'
import {
  badAccept,
  begins,
  choose,
  fill,
  fits,
  goesOn,
  mimeOf,
  nameOf,
  pieceLength,
  piecesIn,
  valuesOf,
} from '../src/testing/person-files.mjs'

const PIECE = 786_432
const MIB = 1_048_576
const GIB = 1_073_741_824

/** When the files of the cases were chosen, in the device's own time. */
const AT = '2026-12-30T14:05:09'
const NOW = '2026-12-30 at 14.05.09'
const a = (n) => 'a'.repeat(n)

/** [name, what the system calls it (null: nothing), its type, what the script is told, what the system ends the type in, when,
 * the names of those chosen before it]. */
const NAMES = [
  ['as it is', 'report.pdf', 'application/pdf', 'report.pdf'],
  ['spaces and signs', 'My report (final) 2,5 & more.pdf', 'application/pdf', 'My report (final) 2,5 & more.pdf'],
  ['accents', 'Relatório de março.pdf', 'application/pdf', 'Relatório de março.pdf'],
  ['another script', '東京の写真.jpg', 'image/jpeg', '東京の写真.jpg'],
  ['no ending', 'Makefile', 'application/octet-stream', 'Makefile'],
  ['an ending that is not its type', 'photo.txt', 'image/png', 'photo.txt'],
  ['a path', '/storage/emulated/0/DCIM/IMG_0042.jpg', 'image/jpeg', 'IMG_0042.jpg'],
  ['a path of Windows', 'C:\\Users\\mira\\notes.txt', 'text/plain', 'notes.txt'],
  ['both signs of a path', 'a/b\\c.txt', 'text/plain', 'c.txt'],
  ['up and out', '../../etc/passwd', 'application/octet-stream', 'passwd'],
  ['an address of the device', 'content://media/external/images/1000042', 'image/jpeg', '1000042'],
  ['a dot first', '.gitignore', 'text/plain', '.gitignore'],
  ['three dots', '...', 'text/plain', '...'],
  ['a space at each end', ' notes.txt ', 'text/plain', ' notes.txt '],
  ['a line break and a zero', 'in\u0000voice\n.pdf', 'application/pdf', 'invoice.pdf'],
  ['the colours of a terminal', '\u001b[31mred\u007f.txt', 'text/plain', '[31mred.txt'],
  ['a control character past ASCII', 'a\u0085b\u009f.txt', 'text/plain', 'ab.txt'],
  ['a control character in a path', '..\u0000/\u0001notes.txt', 'text/plain', 'notes.txt'],
  ['what joins an emoji stays', 'us 👨‍👩‍👧.png', 'image/png', 'us 👨‍👩‍👧.png'],
  ['what nobody sees and is no control character stays', 'a\u202egnp.exe', 'text/plain', 'a\u202egnp.exe'],
  ['no name, a JPEG', null, 'image/jpeg', `Photo ${NOW}.jpg`, 'jpg'],
  ['no name, a JPEG that the system ends in jpeg', null, 'image/jpeg', `Photo ${NOW}.jpg`, 'jpeg'],
  ['no name, a PNG', null, 'image/png', `Photo ${NOW}.png`, 'png'],
  ['no name, a video', null, 'video/mp4', `Video ${NOW}.mp4`, 'mp4'],
  ['no name, a video of an iPhone', null, 'video/quicktime', `Video ${NOW}.mov`, 'qt'],
  ['no name, neither', null, 'application/pdf', `File ${NOW}.pdf`, 'pdf'],
  ['no name, a type without an ending', null, 'image/x-odd', `Photo ${NOW}`, null],
  ['no name and no type', null, 'application/octet-stream', `File ${NOW}`, 'bin'],
  ['no name, early in the day', null, 'image/jpeg', 'Photo 2026-01-02 at 03.04.05.jpg', 'jpg', '2026-01-02T03:04:05'],
  ['an empty name', '', 'image/jpeg', `Photo ${NOW}.jpg`, 'jpg'],
  ['nothing after the path', 'photos/', 'image/jpeg', `Photo ${NOW}.jpg`, 'jpg'],
  ['only a control character after the path', 'photos/\u0007', 'image/jpeg', `Photo ${NOW}.jpg`, 'jpg'],
  ['only spaces', '   ', 'video/mp4', `Video ${NOW}.mp4`, 'mp4'],
  ['only spaces, of other kinds', '\u00a0\u3000', 'image/png', `Photo ${NOW}.png`, 'png'],
  ['one dot', '.', 'text/plain', `File ${NOW}.txt`, 'txt'],
  ['two dots', 'a/..', 'application/pdf', `File ${NOW}.pdf`, 'pdf'],
  ['no name, after another', null, 'image/jpeg', `Photo ${NOW} (2).jpg`, 'jpg', AT, [`Photo ${NOW}.jpg`]],
  [
    'no name, after two others',
    null,
    'image/jpeg',
    `Photo ${NOW} (3).jpg`,
    'jpg',
    AT,
    [`Photo ${NOW}.jpg`, `Photo ${NOW} (2).jpg`],
  ],
  ['no name, after one of another type', null, 'image/jpeg', `Photo ${NOW}.jpg`, 'jpg', AT, [`Photo ${NOW}.png`]],
  [
    'no name and no ending, after another',
    null,
    'application/octet-stream',
    `File ${NOW} (2)`,
    null,
    AT,
    [`File ${NOW}`],
  ],
  ['a name that another has stays', 'a.jpg', 'image/jpeg', 'a.jpg', undefined, undefined, ['a.jpg']],
  ['255 characters', `${a(250)}.jpeg`, 'image/jpeg', `${a(250)}.jpeg`],
  ['256 characters', `${a(251)}.jpeg`, 'image/jpeg', `${a(250)}.jpeg`],
  ['long, the ending kept', `${a(300)}.pdf`, 'application/pdf', `${a(251)}.pdf`],
  ['long after a long path', `/${a(300)}/${a(300)}.pdf`, 'application/pdf', `${a(251)}.pdf`],
  ['long, of two endings the last', `${a(300)}.tar.gz`, 'application/gzip', `${a(252)}.gz`],
  ['long, with no ending', a(300), 'text/plain', a(255)],
  ['long, 15 characters after the dot', `${a(300)}.${'e'.repeat(15)}`, 'text/plain', `${a(239)}.${'e'.repeat(15)}`],
  ['long, 16 after it are no ending', `${a(250)}.${'e'.repeat(16)}`, 'text/plain', `${a(250)}.eeee`],
  ['long, a space after the dot is no ending', `${a(252)}. b`, 'text/plain', `${a(252)}. b`],
  ['longer, a space after the dot is no ending', `${a(253)}. bc`, 'text/plain', `${a(253)}. `],
  ['long, a dot last', `${a(300)}.`, 'text/plain', a(255)],
  ['long, the only dot first', `.${a(300)}`, 'text/plain', `.${a(254)}`],
  ['long, of characters of two halves', `${'😀'.repeat(300)}.png`, 'image/png', `${'😀'.repeat(251)}.png`],
  ['255 characters of two halves', `${'😀'.repeat(251)}.png`, 'image/png', `${'😀'.repeat(251)}.png`],
]

/** [name, the system's word (null: none), what it has for the ending (null: nothing), what the script is told]. */
const TYPES = [
  ['its word', 'image/png', 'image/png', 'image/png'],
  ['its word before the ending', 'text/plain', 'application/pdf', 'text/plain'],
  ['capital letters', 'Image/JPEG', null, 'image/jpeg'],
  ['parameters', 'text/plain; charset=utf-8', 'text/plain', 'text/plain'],
  ['parameters and no space', 'video/webm;codecs="vp9"', null, 'video/webm'],
  ['no word: by the ending', null, 'application/pdf', 'application/pdf'],
  ['an empty word', '', 'image/gif', 'image/gif'],
  ['no type at all', 'jpeg', 'image/jpeg', 'image/jpeg'],
  ['a word that says nothing: by the ending', 'application/octet-stream', 'application/zip', 'application/zip'],
  ['nobody knows', null, null, 'application/octet-stream'],
  ['nobody knows, and says so', 'application/octet-stream', null, 'application/octet-stream'],
]

/** [name, accept, [the name and the type of a file, whether it fits]], or no files where accept is invalid. */
const ACCEPTS = [
  ['missing', null, ['a.pdf', 'application/pdf', true], ['a', 'application/octet-stream', true]],
  ['empty', [], ['a.pdf', 'application/pdf', true], ['a', 'application/octet-stream', true]],
  [
    'a type',
    ['application/pdf'],
    ['a.pdf', 'application/pdf', true],
    ['a', 'application/pdf', true],
    ['a.pdf', 'application/octet-stream', false],
    ['a.pdf', 'application/pdfx', false],
  ],
  [
    'a kind',
    ['image/*'],
    ['a.png', 'image/png', true],
    ['a', 'image/svg+xml', true],
    ['a.png', 'application/octet-stream', false],
    ['a', 'imagery/png', false],
    ['a', 'x-image/png', false],
    ['a.mp4', 'video/mp4', false],
  ],
  [
    'an ending',
    ['.pdf'],
    ['a.pdf', 'application/octet-stream', true],
    ['a.PDF', 'application/pdf', true],
    ['a.b.pdf', 'text/plain', true],
    ['.pdf', 'text/plain', true],
    ['apdf', 'application/pdf', false],
    ['a.pdf.exe', 'application/pdf', false],
    ['a.pdf ', 'application/pdf', false],
  ],
  [
    'an ending of two parts',
    ['.tar.gz'],
    ['a.tar.gz', 'application/gzip', true],
    ['a.gz', 'application/gzip', false],
    ['atar.gz', 'application/gzip', false],
  ],
  [
    'one of them is enough',
    ['image/*', '.pdf', 'text/csv'],
    ['a.heif', 'image/heif', true],
    ['a.pdf', 'application/octet-stream', true],
    ['a.txt', 'text/csv', true],
    ['a.csv', 'text/plain', false],
  ],
  [
    'capital letters, whatever the language of the device',
    ['IMAGE/*', '.TIF', 'Application/PDF'],
    ['a', 'image/gif', true],
    ['a.tif', 'application/octet-stream', true],
    ['SCAN.TIF', 'application/octet-stream', true],
    ['a', 'application/pdf', true],
  ],
  [
    'signs that a type has',
    ['application/vnd.ms-excel', 'image/svg+xml', '.7z', '.c++'],
    ['a', 'application/vnd.ms-excel', true],
    ['a', 'image/svg+xml', true],
    ['a.7z', 'application/octet-stream', true],
    ['a.c++', 'text/plain', true],
    ['a.xls', 'application/vndxms-excel', false],
  ],
  [
    'an entry of 100 characters',
    ['.jpeg', `.${a(99)}`, '.webp'],
    [`b.${a(99)}`, 'text/plain', true],
    ['b.a', 'text/plain', false],
  ],
  ['50 entries', Array(50).fill('.pdf'), ['a.pdf', 'application/pdf', true]],
  ['an entry of 101 characters', ['.jpeg', `.${a(100)}`, '.webp']],
  ['51 entries', Array(51).fill('.pdf')],
  ['not a list', 'image/*'],
  ['a number', ['.pdf', 5]],
  ['null in it', [null]],
  ['any file is no entry', ['*/*']],
  ['a star alone', ['*']],
  ['an empty entry', ['']],
  ['one bad entry among good ones', ['image/*', 'pdf', '.png']],
  ['half a type', ['image/']],
  ['the other half', ['/png']],
  ['three parts', ['a/b/c']],
  ['a star in a name', ['image/p*']],
  ['a star before the ending', ['*.pdf']],
  ['a dot alone', ['.']],
  ['parameters', ['text/plain; charset=utf-8']],
  ['two in one', ['.png,.jpg']],
  ['a space before', [' .pdf']],
  ['a space after', ['image/* ']],
  ['a line break after', ['.pdf\n']],
  ['a letter outside ASCII', ['.café']],
]

/** [name, accept, the ways a phone or a tablet with a camera offers, what Camera takes]. */
const WAYS = [
  ['any file', null, ['photos', 'camera', 'files'], 'photo'],
  ['pictures', ['image/*'], ['photos', 'camera', 'files'], 'photo'],
  ['videos', ['video/*'], ['photos', 'camera', 'files'], 'video'],
  ['pictures and videos', ['video/*', 'image/*'], ['photos', 'camera', 'files'], 'photo'],
  ['JPEG', ['image/jpeg'], ['photos', 'camera', 'files'], 'photo'],
  ['JPEG by its ending', ['.jpg'], ['photos', 'camera', 'files'], 'photo'],
  ['PNG: no camera makes one', ['image/png'], ['photos', 'files']],
  ['PNG and videos', ['image/png', 'video/*'], ['photos', 'camera', 'files'], 'video'],
  ['pictures and a document', ['IMAGE/*', '.pdf'], ['photos', 'camera', 'files'], 'photo'],
  ['a document', ['application/pdf'], ['files']],
  ['a document by its ending', ['.pdf'], ['files']],
  ['sound', ['audio/*'], ['files']],
]

const png = (name, size = 1000, more = {}) => ({ name, mime: 'image/png', size, ...more })
const pdf = (name, size = 1000, more = {}) => ({ name, mime: 'application/pdf', size, ...more })
const closed = { opens: false }
/** [name, what was asked and what the worker has already, the files chosen, which are taken (null: quota), why not]. */
const PICKS = [
  ['nothing chosen', {}, [], []],
  ['one', {}, [png('a.png')], [0]],
  ['one unless more are asked for', {}, [png('a.png'), png('b.png')], [0], ['b.png', 'too_many']],
  ['in the order chosen', { max: 3 }, [png('c.png'), png('a.png'), png('b.png')], [0, 1, 2]],
  [
    'max counts what was chosen, not what is taken',
    { max: 2, accept: ['image/*'] },
    [pdf('a.pdf'), png('b.png'), png('c.png')],
    [1],
    ['a.pdf', 'type'],
    ['c.png', 'too_many'],
  ],
  [
    'past max nothing else is looked at',
    { max: 1, accept: ['image/*'], maxBytes: 10 },
    [png('a.png', 10), pdf('b.pdf', 11, closed)],
    [0],
    ['b.pdf', 'too_many'],
  ],
  [
    'the type before the size',
    { accept: ['image/*'], maxBytes: 10 },
    [pdf('a.pdf', 11, closed)],
    [],
    ['a.pdf', 'type'],
  ],
  ['the size before opening it', { maxBytes: 10 }, [pdf('a.pdf', 11, closed)], [], ['a.pdf', 'too_big']],
  ['as large as it may be', { maxBytes: 10 }, [pdf('a.pdf', 10)], [0]],
  ['one that can not be opened', {}, [pdf('a.pdf', 10, closed)], [], ['a.pdf', 'unreadable']],
  [
    'a folder',
    { accept: null },
    [{ name: 'Photos', mime: 'application/octet-stream', size: 0, opens: false }],
    [],
    ['Photos', 'unreadable'],
  ],
  [
    'a folder where pictures are asked for',
    { accept: ['image/*'] },
    [{ name: 'Photos', mime: 'application/octet-stream', size: 0, opens: false }],
    [],
    ['Photos', 'type'],
  ],
  ['an empty file', {}, [pdf('a.pdf', 0)], [0]],
  [
    'one of each',
    { max: 5, accept: ['image/*', '.pdf'], maxBytes: 5000 },
    [
      png('a.png'),
      { name: 'b.txt', mime: 'text/plain', size: 1 },
      pdf('c.pdf', 5001),
      png('d.png', 5000, closed),
      pdf('e.pdf', 5000),
      png('f.png'),
    ],
    [0, 4],
    ['b.txt', 'type'],
    ['c.pdf', 'too_big'],
    ['d.png', 'unreadable'],
    ['f.png', 'too_many'],
  ],
  ['100 MiB when no size is asked for', {}, [pdf('a.pdf', 100 * MIB)], [0]],
  ['a byte more', {}, [pdf('a.pdf', 100 * MIB + 1)], [], ['a.pdf', 'too_big']],
  ['never more than 100 MiB', { maxBytes: 200 * MIB }, [pdf('a.pdf', 100 * MIB + 1)], [], ['a.pdf', 'too_big']],
  [
    'never more than 20',
    { max: 50 },
    Array.from({ length: 21 }, (_, i) => pdf(`${i + 1}.pdf`)),
    Array.from({ length: 20 }, (_, i) => i),
    ['21.pdf', 'too_many'],
  ],
  ['never less than one', { max: 0 }, [pdf('a.pdf'), pdf('b.pdf')], [0], ['b.pdf', 'too_many']],
  ['never less than a byte', { maxBytes: 0 }, [pdf('a.pdf', 1)], [0]],
  ['the 40th file', { max: 2, kept: { files: 38, bytes: 38 } }, [pdf('a.pdf'), pdf('b.pdf')], [0, 1]],
  ['the 41st: none of them', { max: 2, kept: { files: 39, bytes: 39 } }, [pdf('a.pdf'), pdf('b.pdf')], null],
  [
    'what is refused takes no room',
    { max: 2, maxBytes: 10, kept: { files: 39, bytes: 39 } },
    [pdf('a.pdf', 11), pdf('b.pdf', 10)],
    [1],
    ['a.pdf', 'too_big'],
  ],
  ['1 GiB in all', { kept: { files: 11, bytes: GIB - 1000 } }, [pdf('a.pdf', 1000)], [0]],
  ['a byte more in all', { kept: { files: 11, bytes: GIB - 1000 } }, [pdf('a.pdf', 1001)], null],
  ['nothing chosen with no room left', { kept: { files: 40, bytes: GIB } }, [], []],
]

const PHOTO = { name: 'beach.jpg', mime: 'image/jpeg', size: 2_000_000, width: 4032, height: 3024 }
const NOTE = { name: 'notes.txt', mime: 'text/plain', size: 5 }
const FIRST = { offset: 0, data: 'aGVsbG8=' }
/** [name, the file, its piece, args, what the function gets; null: invalid]. */
const FILLS = [
  [
    'each, typed',
    PHOTO,
    FIRST,
    {
      ...{ data: '$data', offset: '$offset', more: '$more', last: '$last', name: '$name', mime: '$mime' },
      ...{ size: '$size', w: '$width', h: '$height' },
    },
    {
      ...{ data: 'aGVsbG8=', offset: 0, more: true, last: false, name: 'beach.jpg', mime: 'image/jpeg' },
      ...{ size: 2_000_000, w: 4032, h: 3024 },
    },
  ],
  [
    'the last piece',
    PHOTO,
    { offset: 2 * PIECE, data: 'YQ==' },
    { offset: '$offset', more: '$more', last: '$last' },
    { offset: 1_572_864, more: false, last: true },
  ],
  [
    'an empty file: one piece, the last',
    { ...NOTE, size: 0 },
    { offset: 0, data: '' },
    { data: '$data', offset: '$offset', size: '$size', more: '$more', last: '$last' },
    { data: '', offset: 0, size: 0, more: false, last: true },
  ],
  [
    'at any depth',
    NOTE,
    FIRST,
    { to: { room: 'r1', file: { called: '$name', parts: [{ at: '$offset', bytes: ['$data'] }] } } },
    { to: { room: 'r1', file: { called: 'notes.txt', parts: [{ at: 0, bytes: ['aGVsbG8='] }] } } },
  ],
  [
    'the same one twice',
    NOTE,
    FIRST,
    { name: '$name', title: '$name', all: ['$name', '$name'] },
    { name: 'notes.txt', title: 'notes.txt', all: ['notes.txt', 'notes.txt'] },
  ],
  [
    'without a value its key goes',
    NOTE,
    FIRST,
    { name: '$name', width: '$width', height: '$height', box: { w: '$width', h: '$height' } },
    { name: 'notes.txt', box: {} },
  ],
  [
    'without a value null in a list',
    NOTE,
    FIRST,
    { box: ['$width', '$height', '$size'], each: [{ w: '$width' }] },
    { box: [null, null, 5], each: [{}] },
  ],
  [
    'everything else stays',
    PHOTO,
    FIRST,
    { upload: 'u1', n: 7, half: 0.5, yes: true, nothing: null, list: [], none: {}, empty: '' },
    { upload: 'u1', n: 7, half: 0.5, yes: true, nothing: null, list: [], none: {}, empty: '' },
  ],
  [
    'only a whole string',
    PHOTO,
    FIRST,
    { a: '$name.jpg', b: ' $name', c: '$NAME', d: '$', e: 'name', f: '$$name', g: '{$name}' },
    { a: '$name.jpg', b: ' $name', c: '$NAME', d: '$', e: 'name', f: '$$name', g: '{$name}' },
  ],
  [
    'the words of other wires are words here',
    PHOTO,
    FIRST,
    { a: '$seq', b: '$pcm', c: '$session', d: '$w', e: '$file' },
    { a: '$seq', b: '$pcm', c: '$session', d: '$w', e: '$file' },
  ],
  ['never a key', PHOTO, FIRST, { $name: 'x', $data: '$mime' }, { $name: 'x', $data: 'image/jpeg' }],
  [
    'what is put in is not read again',
    { ...NOTE, name: '$data' },
    FIRST,
    { name: '$name', data: '$data', also: ['$name'] },
    { name: '$data', data: 'aGVsbG8=', also: ['$data'] },
  ],
  ['nothing to put in', PHOTO, FIRST, {}, {}],
  ['the piece twice', NOTE, FIRST, { data: '$data', again: '$data' }, null],
  ['the piece twice, deep in lists', NOTE, FIRST, { a: [[{ b: '$data' }], 1], c: { d: ['$data'] } }, null],
]

/** [name, size, offset, how many pieces go from there, the first and the last: [where it begins, how long it is]]; null: invalid. */
const PIECES = [
  ['an empty file', 0, 0, 1, [0, 0], [0, 0]],
  ['one byte', 1, 0, 1, [0, 1], [0, 1]],
  ['a byte less than a piece', PIECE - 1, 0, 1, [0, 786_431], [0, 786_431]],
  ['exactly one piece', PIECE, 0, 1, [0, 786_432], [0, 786_432]],
  ['one piece and a byte', PIECE + 1, 0, 2, [0, 786_432], [786_432, 1]],
  ['exactly two', 2 * PIECE, 0, 2, [0, 786_432], [786_432, 786_432]],
  ['100 MiB', 100 * MIB, 0, 134, [0, 786_432], [104_595_456, 262_144]],
  ['one piece and a byte, from the second', PIECE + 1, PIECE, 1, [786_432, 1], [786_432, 1]],
  ['from inside a piece', 2 * PIECE, 100, 2, [100, 786_432], [786_532, 786_332]],
  ['from the last byte', 2 * PIECE, 2 * PIECE - 1, 1, [1_572_863, 1], [1_572_863, 1]],
  ['100 MiB, from the hundredth piece', 100 * MIB, 100 * PIECE, 34, [78_643_200, 786_432], [104_595_456, 262_144]],
  ['100 MiB, its last piece', 100 * MIB, 104_595_456, 1, [104_595_456, 262_144], [104_595_456, 262_144]],
  ['at the end', PIECE, PIECE, null],
  ['past the end', PIECE, PIECE + 1, null],
  ['past the end of an empty file', 0, 1, null],
  ['before the start', PIECE, -1, null],
]

/**
 * [name, size, offset, how long the request waited for its turn, how long each piece takes in ms, where the ones that go
 * begin, sent, whether it was all of it]. More pieces are timed than go, where the clock stops them.
 */
const TURNS = [
  ['a second is over after the third', 10 * PIECE, 0, 0, [400, 400, 400, 400], [0, PIECE, 2 * PIECE], 3 * PIECE, false],
  ['to the dot: no more', 10 * PIECE, 0, 0, [500, 500, 500], [0, PIECE], 2 * PIECE, false],
  ['a millisecond before: one more', 10 * PIECE, 0, 0, [500, 499, 500], [0, PIECE, 2 * PIECE], 3 * PIECE, false],
  ['one slow piece', 10 * PIECE, 0, 0, [30_000, 10], [0], PIECE, false],
  ['the file ends first', 2 * PIECE + 5, 0, 0, [10, 10, 10], [0, PIECE, 2 * PIECE], 2 * PIECE + 5, true],
  ['the file ends as the second does', 2 * PIECE, 0, 0, [600, 600], [0, PIECE], 2 * PIECE, true],
  ['an empty file', 0, 0, 0, [10], [0], 0, true],
  ['from where the last one ended', 4 * PIECE, 2 * PIECE, 0, [10, 10], [2 * PIECE, 3 * PIECE], 4 * PIECE, true],
  ['one piece goes, however long it waited', 3 * PIECE, 0, 5000, [10, 10, 10], [0], PIECE, false],
  ['the wait counts', 5 * PIECE, 0, 700, [200, 200, 200], [0, PIECE], 2 * PIECE, false],
]

/** What the ways are, by the rules: Photos for a picture or a video, Camera for what it makes. */
function waysOf(accept) {
  const all = !accept?.length
  const pictures = all || accept.some((e) => /^(image|video)\//i.test(e) || e.toLowerCase() === '.jpg')
  const takes = fits(accept, { name: 'Photo.jpg', mime: 'image/jpeg' })
    ? 'photo'
    : fits(accept, { name: 'Video.mp4', mime: 'video/mp4' })
      ? 'video'
      : undefined
  return [[...(pictures ? ['photos'] : []), ...(takes ? ['camera'] : []), 'files'], takes]
}

function piecesFrom(size, offset) {
  const pieces = []
  let at = offset
  do {
    pieces.push([at, pieceLength(size, at)])
    at += pieceLength(size, at)
  } while (at < size)
  return pieces
}

function turnOf(size, offset, waited, took) {
  const sends = []
  let at = offset
  let clock = waited
  do {
    sends.push(at)
    clock += took[sends.length - 1]
    at += pieceLength(size, at)
  } while (at < size && goesOn(clock))
  return [sends, at, at >= size]
}

/** The rules find what the case says, or this stops: one of the two is wrong. */
function same(list, name, found, said) {
  if (isDeepStrictEqual(found, said)) return
  throw new Error(`files.json › ${list} › ${name}: ${JSON.stringify(found)}, and the case says ${JSON.stringify(said)}`)
}

export function filesVectors({ said, unique }) {
  const names = unique(NAMES).map(([name, given, mime, told, ending, at = AT, before]) => {
    same('names', name, nameOf(given, mime, at, ending, before), told)
    return { name, given, mime, ...(ending !== undefined && { at, ending }), ...(before && { before }), told }
  })
  const types = unique(TYPES).map(([name, given, ending, mime]) => {
    same('types', name, mimeOf(given, ending), mime)
    return { name, said: given, ending, mime }
  })
  const accepts = unique(ACCEPTS).map(([name, accept, ...files]) => {
    same('accepts', name, badAccept(accept) === null, files.length > 0)
    const looked = files.map(([called, mime, fit]) => {
      same('accepts', `${name}, ${called}, ${mime}`, fits(accept, { name: called, mime }), fit)
      return { name: called, mime, fits: fit }
    })
    return { name, accept, valid: files.length > 0, ...(files.length > 0 && { files: looked }) }
  })
  const ways = unique(WAYS).map(([name, accept, offered, takes]) => {
    same('ways', name, waysOf(accept), [offered, takes])
    return said({ name, accept, ways: offered, takes })
  })
  const picks = unique(PICKS).map(([name, { kept, ...asked }, chosen, taken, ...why]) => {
    const refused = why.map(([called, reason]) => ({ name: called, why: reason }))
    const seen = chosen.map(({ opens, ...file }, at) => ({ ...file, at, unreadable: opens === false }))
    const found = choose(asked, seen, kept)
    const answer = found && { files: found.files.map((f) => f.at), refused: found.refused }
    same('picks', name, answer, taken && { files: taken, refused })
    return { name, ...said({ ...asked, kept }), chosen, ...(taken ? { files: taken, refused } : { quota: true }) }
  })
  const fills = unique(FILLS).map(([name, file, piece, args, gets]) => {
    same('fills', name, piecesIn(args) > 1, gets === null)
    if (gets === null) return { name, file, ...piece, args, invalid: true }
    same('fills', name, fill(args, valuesOf(file, piece.offset, piece.data)), gets)
    return { name, file, ...piece, args, gets }
  })
  const pieces = unique(PIECES).map(([name, size, offset, count, first, last]) => {
    same('pieces', name, begins(size, offset), count !== null)
    if (count === null) return { name, size, offset, valid: false }
    const found = piecesFrom(size, offset)
    same('pieces', name, [found.length, found[0], found.at(-1)], [count, first, last])
    return { name, size, offset, valid: true, count, first, last }
  })
  const turns = unique(TURNS).map(([name, size, offset, waited, took, begin, sent, ended]) => {
    same('turns', name, turnOf(size, offset, waited, took), [begin, sent, ended])
    return { name, size, offset, waited, took, begin, sent, ended }
  })
  return { names, types, accepts, ways, picks, fills, pieces, turns }
}
