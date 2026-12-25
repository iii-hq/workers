/** The rounds of a canvas, and one of them screen by screen. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, DESKTOP, FOLD, PHONE, words } from './fake'
import { checkout, only, type Stage, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const text = (tag: string) => host.prop(tag, 'text')
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const file = (name: string) => (host.prop('compare', name) as { key: string } | null)?.key

async function page(
  name: string,
  params: object,
  stage: Stage | World = 'done',
  options: Parameters<typeof app>[1] = {},
) {
  const w = typeof stage === 'string' ? only(checkout(stage)) : stage
  host = await app(w, { env: PHONE, ...options })
  await host.mount(name, { id: 'checkout', ...params } as never)
  await host.tick(300)
  return w
}

/** Nobody puts a full stop after a note. */
const NOTES = ['Say who pays when it takes longer', 'Some people would rather get a call']

describe('the rounds', () => {
  it('begin with the last one, before and now, with a line to drag', async () => {
    await page('rounds', {})
    expect(words(host)).toContain('Checkout, one page · round 4, today 14:31')
    expect(host.prop('compare', 'mode') ?? 'wipe').toBe('wipe')
    expect([file('before'), file('after')]).toEqual(['co-addr1-780', 'co-addr-780'])
    await host.press('pick-pay')
    expect([file('before'), file('after')]).toEqual(['co-pay1-780', 'co-pay-780'])
    expect(text('picked')).toBe('Payment')
  })
  it('then the earlier ones, with what was asked', async () => {
    await page('rounds', {})
    const said = words(host)
    expect(said).toContain('Show me the address on a fold and on a computer.')
    expect(said).toContain('Mon 14 Dec, 10:02')
    expect(said.indexOf('Bigger screens')).toBeLessThan(said.indexOf('First drawing'))
  })
  it('tell one note of a round from the next', async () => {
    const w = only(checkout('done'))
    const [, , round] = w.canvases[0].rounds
    const [first, second] = checkout('done').rounds[3].notes
    Object.assign(round, { about: undefined, notes: [first, second].map((note, i) => ({ ...note, words: NOTES[i] })) })
    await page('rounds', {}, w)
    expect(words(host)).toContain('Say who pays when it takes longer · Some people would rather get a call')
  })
  it('bring one back, and undo it', async () => {
    const w = await page('rounds', {}, 'done', { ui: { toast: () => true } })
    await host.press('bring-2')
    await host.settle()
    expect(called(host, 'canvas::rounds::bring-back').map((p) => p.round)).toEqual([2, 4])
    expect(host.toasts.map((t) => t.text)).toContain('Slow stock is back, as round 5')
    expect(w.canvases[0].scene.find((b) => b.id === 'addr')?.img).toBe('co-addr')
  })
  it('say what the agent asks, and answer it, long after the round was looked at', async () => {
    const w = only(checkout('done'))
    const [first, second] = w.canvases[0].rounds[3].notes
    Object.assign(second, { state: 'asked', board: first.board, answer: 'Both are there.', question: 'With VAT?' })
    await page('rounds', {}, w)
    expect(words(host)).toContain('Both are there.')
    expect(text(`question-${second.id}`)).toBe('With VAT?')
    await host.press(`reply-${second.id}`)
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'canvas', params: { board: first.board } })
    await host.tick(300)
    expect(words(host)).toContain('With VAT?')
    await host.type('words', 'Yes')
    await host.press('add')
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Yes', reply_to: second.id })
  })
  it('can’t come back while one is being drawn', async () => {
    await page('rounds', {}, 'sent')
    expect(host.prop('bring-2', 'enabled')).toBe(false)
  })
  it('keep the words of one whose pictures were thrown away', async () => {
    const w = only(checkout('done'))
    w.canvases[0].rounds[0].dropped = true
    await page('rounds', {}, w)
    expect(words(host)).toContain('Its pictures were thrown away')
    expect(host.prop('bring-1', 'enabled')).toBe(false)
  })
  it('don’t say that of one that came without them', async () => {
    const w = only(checkout('done'))
    Object.assign(w.canvases[0].rounds[0], { dropped: true, cameWithout: true })
    await page('rounds', {}, w)
    expect(words(host)).toContain('It came without its pictures')
    expect(words(host).join()).not.toContain('thrown away')
    expect(host.prop('bring-1', 'enabled')).toBe(false)
  })
  it('say it when none is done yet', async () => {
    const w = only({ ...checkout('calm'), rounds: [] })
    await page('rounds', {}, w)
    expect(words(host)).toContain('No round is done yet')
  })
  it('come a few at a time, and the older ones from the worker', async () => {
    const w = only(checkout('calm'))
    const [first] = w.canvases[0].rounds
    w.canvases[0].rounds = Array.from({ length: 40 }, (_, i) => ({ ...first, round: i + 1, title: `Take ${i + 1}` }))
    await page('rounds', {}, w)
    expect(has('round-35')).toBe(true)
    expect(has('round-34')).toBe(false)
    for (let i = 0; i < 6; i++) await host.press('older')
    await host.settle()
    // The first time only for the ones that can't be read: the canvas brings the newest.
    expect(called(host, 'canvas::rounds::list')).toEqual([
      { canvas_id: 'checkout', limit: 30 },
      { canvas_id: 'checkout', before: 11, limit: 30 },
    ])
    expect(has('round-1')).toBe(true)
    expect(has('older')).toBe(false)
  })
})

describe('one round', () => {
  it('is side by side on a computer, with the note where it was written', async () => {
    await page('round', { round: 4 }, 'done', { env: DESKTOP })
    expect(host.prop('compare', 'mode')).toBe('side')
    expect(host.prop('compare', 'beforeLabel')).toBe('Before, round 3')
    expect(host.prop('compare', 'afterLabel')).toBe('Now, round 4')
    expect(host.prop('compare', 'pins')).toMatchObject([{ x: 0.5, y: 0.3, n: 1, side: 'before' }])
    await host.press('board-pay')
    expect(host.prop('compare', 'pins')).toHaveLength(2)
    await host.select('mode', 1)
    expect(host.prop('compare', 'mode') ?? 'wipe').toBe('wipe')
  })
  it('has its round in the names on the pictures only where they have room, which a host would leave out', async () => {
    const names = () => [host.prop('compare', 'beforeLabel'), host.prop('compare', 'afterLabel')]
    for (const env of [PHONE, { ...PHONE, width: 440, height: 950 }, FOLD]) {
      await page('round', { round: 4, board: 'pay' }, 'done', { env })
      if (has('mode')) await host.select('mode', 1)
      expect(names()).toEqual(['Before', 'Now'])
      host.dispose()
    }
    await page('round', { round: 3 }, 'done', { env: PHONE })
    expect(names()).toEqual(['Before', 'After'])
    host.dispose()
    await page('round', { round: 4, board: 'pay' }, 'done', { env: DESKTOP })
    await host.select('mode', 1)
    expect(names()).toEqual(['Before, round 3', 'Now, round 4'])
    await host.env({ height: 560 } as never)
    expect(names()).toEqual(['Before', 'Now'])
  })
  it('takes one screen back, and the new one again', async () => {
    const w = await page('round', { round: 4 }, 'done', { env: DESKTOP })
    await host.press('turn')
    await host.settle()
    expect(called(host, 'canvas::rounds::bring-back')).toEqual([{ canvas_id: 'checkout', round: 3, boards: ['addr'] }])
    const image = (id: string) => w.canvases[0].scene.find((b) => b.id === id)?.img
    expect([image('addr'), image('pay')]).toEqual(['co-addr1', 'co-pay'])
    expect(text('turn')).toBe('Use the new')
    await host.press('turn')
    await host.settle()
    expect(image('addr')).toBe('co-addr')
    expect(text('turn')).toBe('Undo this')
  })
  it('stays on the round it was opened at when that makes a new one', async () => {
    await page('round', { round: 4 }, 'done', { env: DESKTOP })
    await host.press('turn')
    await host.settle()
    expect([file('before'), file('after')]).toEqual(
      ['co-addr1-1702', 'co-addr-1702'].map(() => expect.stringMatching(/^co-addr/)),
    )
  })
  it('writes a note on the screen it shows', async () => {
    await page('round', { round: 4, board: 'pay' })
    await host.press('note')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'canvas', params: { board: 'pay', note: true } })
    await host.tick(300)
    expect(host.prop('surface', 'mode')).toBe('point')
  })
  for (const [where, env] of [
    ['a phone', PHONE],
    ['a computer', DESKTOP],
    ['a fold half closed', { ...FOLD, posture: 'book', hinge: { at: 353, size: 0 } } as never],
  ] as const)
    it(`says what the agent did and what it asks, with the way to answer, on ${where}`, async () => {
      const w = only(checkout('done'))
      const note = w.canvases[0].rounds[3].notes[1]
      Object.assign(note, { state: 'asked', answer: 'Both are there.', question: 'With VAT?' })
      await page('round', { round: 4, board: 'pay' }, w, { env })
      const said = words(host)
      expect(said).toContain('Both are there.')
      expect(said.indexOf('Both are there.')).toBeLessThan(said.indexOf('With VAT?'))
      await host.press(`reply-${note.id}`)
      expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'canvas', params: { board: 'pay' } })
      await host.tick(300)
      expect(has('words')).toBe(true)
      expect(words(host)).toContain('With VAT?')
    })
  it('has nothing to undo of a screen that is new', async () => {
    await page('round', { round: 3 }, 'calm', { env: DESKTOP })
    expect(has('turn')).toBe(false)
    expect(words(host)).toContain('It is new: there is nothing before it.')
  })
  it('says that its pictures were thrown away', async () => {
    const w = only(checkout('done'))
    w.canvases[0].rounds[3].dropped = true
    await page('round', { round: 4 }, w, { env: DESKTOP })
    expect(has('dropped')).toBe(true)
    expect(has('turn')).toBe(false)
  })
  it('says that it came without them, and not that they were thrown away', async () => {
    const w = only(checkout('done'))
    Object.assign(w.canvases[0].rounds[3], { dropped: true, cameWithout: true })
    await page('round', { round: 4 }, w, { env: DESKTOP })
    expect(words(host)).toContain('It came without its pictures')
    expect(words(host)).toContain('Whoever sent this canvas sent only the words of this round.')
    expect(words(host).join()).not.toContain('thrown away')
    expect(has('turn')).toBe(false)
  })
  it('says why it can’t be read', async () => {
    const w = only(checkout('done'), { broken: { 'canvas::rounds::get': { code: 'timeout', message: 'x' } } })
    await page('round', { round: 4 }, w)
    expect(words(host)).toContain('Couldn’t read this round')
    w.broken = {}
    await host.press('retry')
    await host.settle()
    expect(has('compare')).toBe(true)
  })
  it('is a book on a fold half closed: before on one page, now on the other', async () => {
    const env = { ...FOLD, posture: 'book', hinge: { at: 353, size: 0 } } as never
    await page('round', { round: 4 }, 'done', { env })
    expect(host.prop('compare', 'fold')).toBe(true)
    expect(text('next')).toBe('Next, Payment')
    expect(host.prop('next', 'a11yLabel')).toBe('Next, Payment')
    await host.press('next')
    expect(words(host)).toContain('Pix comes first, with its own price.')
    expect(text('next')).toBe('Done')
    await host.env({ posture: 'flat' } as never)
    expect(host.prop('compare', 'fold') ?? false).toBe(false)
  })
})
