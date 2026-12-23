/** Which part of an agent's words is said where not all of them have room: the one that asks. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { askOf } from '../src/model/ask'
import { app, calm, DESKTOP, FOLD, PHONE } from './fake'
import { heights, type Node } from './letters'
import { checkout, loans, only, repair, type World, world } from './world'

const never = () => false
const upTo = (n: number) => (words: string) => words.length <= n

describe('the part that asks', () => {
  const LAST: [what: string, words: string, asks: string][] = [
    [
      'comes after what was done',
      'The foldable list now has 18 classes, Monday to Saturday (21-26 Dec), with spots and holds on each row; the last two are empty. Keep them in place, or move them last?',
      'Keep them in place, or move them last?',
    ],
    ['has an explanation after it', 'I made it green. Keep it? It is the colour of the shop.', 'Keep it?'],
    ['comes with no space before it', 'There are 18 on each row.Keep them in place?', 'Keep them in place?'],
    ['comes after a number with no space', 'It says R$ 1.50 for 3.Keep it?', 'Keep it?'],
    ['comes after a line', 'What I did:\n- the list\n- the price\n- Keep both?', 'Keep both?'],
    ['is in small letters', 'moved them last. keep them there?', 'keep them there?'],
    ['is in brackets', 'I took it off. (Or do you want it back?)', '(Or do you want it back?)'],
    ['comes after a price', 'Pix is R$ 1.50 less, e.g. R$ 387. Does it say so?', 'Does it say so?'],
    ['has a price', 'It is one page. Should it say R$ 1.50, or 5% less?', 'Should it say R$ 1.50, or 5% less?'],
    ['has "e.g."', 'It is one page. Should others, e.g. Payment, be too?', 'Should others, e.g. Payment, be too?'],
    ['has "vs."', 'It is one page. Is it Pix vs. Card?', 'Is it Pix vs. Card?'],
    ['has the hour', 'It is short. Open at 9 a.m. or at 10?', 'Open at 9 a.m. or at 10?'],
    ['comes after the hour', 'It opens at 9 a.m. Is it too early?', 'Is it too early?'],
    ['has a file', 'It is one page. Is cart.html still used?', 'Is cart.html still used?'],
    ['has an address', 'It is one page. Is acme.shop/pay?by=pix still used?', 'Is acme.shop/pay?by=pix still used?'],
    ['has a name with a point', 'It is one page. Is Node.JS enough?', 'Is Node.JS enough?'],
    [
      'has a quoted one',
      'It is one page. Say “Are you sure?” on it, or nothing?',
      'Say “Are you sure?” on it, or nothing?',
    ],
    ['comes after a quoted one', 'The button says “Pay now?”. Is it too short?', 'Is it too short?'],
    ['is before a quoted one that asks nothing', 'Keep it? The button says “Pay now?”.', 'Keep it?'],
    ['waits', 'It is one page. Keep it... or not?', 'Keep it... or not?'],
    ['comes after a pause', 'It is one page… Keep it?', 'Keep it?'],
    ['is loud', 'It is one page! Keep it?!', 'Keep it?!'],
    ['is Spanish', 'Es una página. ¿La dejo así?', '¿La dejo así?'],
    ['is Japanese', '一覧は18件です。このままにしますか？', 'このままにしますか？'],
    ['is Japanese, with a number right after', '一覧です。このままにしますか？3件は満席です。', 'このままにしますか？'],
    ['is Arabic', 'القائمة جاهزة. هل أتركها؟', 'هل أتركها؟'],
  ]
  it.each(LAST)('when it %s', (_, words, asks) => {
    expect(askOf(words, never)).toBe(asks)
  })
  it('is all of it while that has room', () => {
    const words = 'It is one page. Keep it?'
    expect(askOf(words, upTo(24))).toBe(words)
    expect(askOf(words, upTo(23))).toBe('Keep it?')
  })
  it('is as many of the last questions as have room, and always the last one', () => {
    const words = 'I did it. Keep the first? Keep the second? Keep the third? Say so.'
    expect(askOf(words, upTo(50))).toBe('Keep the first? Keep the second? Keep the third?')
    expect(askOf(words, upTo(40))).toBe('Keep the second? Keep the third?')
    expect(askOf(words, upTo(20))).toBe('Keep the third?')
    expect(askOf(words, never)).toBe('Keep the third?')
  })
  it('is none that something else was said after', () => {
    const words = 'Is it blue enough for you? I made it green. Should it stay as it is?'
    expect(askOf(words, upTo(60))).toBe('Should it stay as it is?')
  })
  const GOES_ON: [what: string, words: string, asks: string][] = [
    [
      'begins with "And"',
      'I left the email out. Can we ask for it as well? And should it be required?',
      'Can we ask for it as well? And should it be required?',
    ],
    ['begins with "Or"', 'It is one page. The coupon is a link. Or do you want it as a field?', ''],
    ['begins with "But"', 'It is one page. It says so twice. But is that what you meant by it?', ''],
    ['begins with "E"', 'É uma página. O email saiu. E ele deve ser obrigatório para todos?', ''],
    ['begins with "Ou"', 'É uma página. O email saiu. Ou você quer que ele fique ali?', ''],
    ['begins with "Mas"', 'É uma página. O email saiu. Mas ele deve voltar no fim da compra?', ''],
    ['is in brackets', 'It is one page. The coupon is a link. (Or do you want it as a field?)', ''],
    ['has few words', 'It is one page. The total comes first now. Keep it there?', ''],
  ]
  it.each(GOES_ON)('has the sentence before it when it says nothing alone: it %s', (_, words, asks) => {
    const both = asks || words.slice(words.indexOf('. ') + 2)
    expect(askOf(words, never, upTo(both.length))).toBe(both)
    // Not when the two have no room: then the end of it would be missing.
    expect(askOf(words, never, upTo(both.length - 1))).toBe(both.slice(both.search(/[.?] /) + 2))
  })
  it('has the ones before that one too, for as long as each goes on from another', () => {
    const words = 'I did it. The list is one page now. And the total is in it. Or not?'
    expect(askOf(words, never, upTo(60))).toBe('The list is one page now. And the total is in it. Or not?')
  })
  it('is alone when it begins with a word that only looks like one of these', () => {
    for (const asks of ['Ordering by the date is what you want here?', 'Eu deixo o email no fim da compra?'])
      expect(askOf(`It is one page. ${asks}`, never, upTo(99))).toBe(asks)
  })
  it('is all of it when it asks nothing, or is one long question', () => {
    const [tells, asks] = ['Tell me which of the two you want. I made both.', `Is it ${'very '.repeat(80)}long?`]
    expect(askOf(tells, never)).toBe(tells)
    expect(askOf(asks, never)).toBe(asks)
    expect(askOf('', never)).toBe('')
  })
  it('is found in no time in the longest there can be', () => {
    const long = 'I moved 1.50 of it, e.g. "this?" and that... '.repeat(90)
    const from = performance.now()
    for (let i = 0; i < 20; i++) expect(askOf(`${long}Keep it?`, never)).toBe('Keep it?')
    expect((performance.now() - from) / 20).toBeLessThan(20)
  })
})

let host: TestHost
describe('a question that is long', () => {
  afterEach(() => {
    calm(host)
    host.dispose()
  })
  const [DID, ASK] = [
    'The foldable list now has 18 classes, Monday to Saturday (21-26 Dec), with spots and holds on each row; the last two are full.',
    'Keep them in place, or move them last?',
  ]
  const WHOLE = `${DID} ${ASK}`
  const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
  /** What is seen, and what a screen reader says. */
  const seen = (tag: string, prop = 'text') => [host.prop(tag, prop), String(host.prop(tag, 'a11yLabel'))]
  async function open(page: string, params: object, w: World, env: object): Promise<void> {
    host = await app(w, { env })
    await host.mount(page, params as never)
    await host.tick(300)
  }
  const asked = () => {
    const w = only({ ...checkout('done'), seen: 4 })
    Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'asked', question: WHOLE })
    return w
  }
  const news = () => {
    const canvas = loans(1)
    for (const note of canvas.rounds[1].notes) if (note.question) note.question = WHOLE
    return canvas
  }
  const TABLE = { ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } }
  for (const [where, env, page] of [
    ['a phone', PHONE, 'canvas'],
    ['a fold', FOLD, 'canvas'],
    ['a computer', DESKTOP, 'canvas'],
    ['a fold on the table', TABLE, 'play'],
  ] as const)
    it(`asks where the next notes are written, on ${where}`, async () => {
      await open(page, { id: 'checkout', board: 'pay' }, asked(), env)
      // Beside a computer's canvas, whose letters don't grow, there is room for all of it.
      expect(seen('asks-words')).toEqual([env === DESKTOP ? WHOLE : ASK, WHOLE])
      await host.press('answer-it')
      // Over the field it is whole.
      if (page === 'canvas') expect(host.findAll({ type: 'Text' }).some((n) => n.props?.text === WHOLE)).toBe(true)
    })
  it('is whole among the answers of its round', async () => {
    await open('canvas', { id: 'checkout' }, asked(), DESKTOP)
    await host.press('round-4')
    await host.tick(300)
    expect(host.prop('question-n2', 'text')).toBe(WHOLE)
  })
  it('asks in the library', async () => {
    await open('root', {}, world({ canvases: [repair('done'), news()] }), PHONE)
    expect(seen('news-loans', 'title')).toEqual([ASK, `${WHOLE} Loans desk`])
    host.dispose()
    await open('root', {}, world({ canvases: [news()] }), PHONE)
    expect(seen('news-title')).toEqual([ASK, WHOLE])
    // Beside its pictures, in as many lines as large letters need for a short one.
    const lines = host.prop('news-title', 'maxLines') as number
    for (const times of [1, 1.6, 2]) {
      const title = {
        ...host.find('news-title'),
        props: { ...host.find('news-title').props, maxLines: 99 },
      } as unknown as Node
      const all = heights({ type: 'Column', slots: { a: [title] } }, 138, 9999, times).get('news-title') as number
      const size = Number(host.prop('news-title', 'size'))
      expect(Math.round(all / (size * times * (24 / 18)))).toBeLessThanOrEqual(lines)
    }
    host.dispose()
    await open('root', {}, world({ canvases: [news(), repair('done'), checkout('done')] }), DESKTOP)
    expect(seen('new-loans', 'title')).toEqual([ASK, `${WHOLE} Loans desk`])
    // One alone has the whole width: all of it has room there.
    host.dispose()
    await open('root', {}, world({ canvases: [news()] }), DESKTOP)
    expect(host.prop('new-loans', 'title')).toBe(WHOLE)
  })
  it('asks on Home', async () => {
    for (const [size, w, h] of [
      ['S', 138, 112],
      ['M', 320, 112],
    ] as const) {
      host = await app(world({ canvases: [news()] }), {})
      await host.mountWidget('current', {} as never, { size, w, h })
      await host.tick(300)
      expect(has('current-title')).toBe(true)
      expect(seen('current-title')).toEqual([ASK, WHOLE])
      if (size === 'S') host.dispose()
    }
  })
  it('asks where nothing was measured yet', async () => {
    host = await app(world({ canvases: [news()] }), {})
    await host.mountWidget('current', {} as never, { size: 'M', w: 0, h: 0 })
    await host.tick(300)
    expect(seen('current-title')).toEqual([ASK, WHOLE])
  })
})
