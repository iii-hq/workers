/** What a round brought stays until the person says that they read it, and what the agent asked until it is answered. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP, FOLD, Held, PHONE, words } from './fake'
import { checkout, ends, only, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

const text = (tag: string) => host.prop(tag, 'text')
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const files = (id: string) =>
  (host.prop('surface', 'boards') as { id: string; files?: { key: string }[] }[]).find((b) => b.id === id)?.files?.[0]
    .key
const top = () => host.deck[host.deck.length - 1]
/** The worker was told that they were read. */
const read = () => called(host, 'canvas::update').filter((p) => 'seen_round' in p)

const ASKED = 'Keep them in place, or move them last?'
/** Round 4 is done: the agent asks about the second of its three notes. */
function asks(more: Record<number, string> = {}, seen = 3): World {
  const w = only({ ...checkout('done'), seen })
  for (const [i, question] of Object.entries({ 1: ASKED, ...more }))
    Object.assign(w.canvases[0].rounds[3].notes[Number(i)], { state: 'asked', question })
  return w
}
/** Two notes for the next round, which aren't the ones of the last. */
const unsent = () => checkout('draft').drafts.map((one) => ({ ...one, id: `next-${one.id}` }))
async function open(w: World, env: object, params: object = {}): Promise<World> {
  const storage = host?.storage ? (Object.fromEntries(host.storage) as never) : undefined
  host?.dispose()
  host = await app(w, { env, ...(storage ? { storage } : {}) })
  await host.mount('canvas', { id: 'checkout', ...params } as never)
  await host.tick(300)
  return w
}
const fresh = async (w: World, env: object) => {
  host = undefined as never
  return open(w, env)
}
const write = async (said: string) => {
  await host.press('surface', 'pay', 0.6, 0.6)
  await host.type('words', said)
}
const settle = async () => {
  await host.settle()
  await host.tick(300)
}

const WIDE = [
  ['a computer', DESKTOP],
  ['a fold', FOLD],
] as const
const ALL = [...WIDE, ['a phone', PHONE]] as const

describe('the answers of a round', () => {
  for (const [where, env] of ALL) {
    it(`are there again once a note was begun and given up, on ${where}`, async () => {
      await fresh(asks(), env)
      expect(text('panel-title')).toBe('2 screens changed')
      const wide = env !== PHONE
      if (!wide) await host.press('next')
      expect(text('question-n2')).toBe(ASKED)
      const view = host.prop('surface', 'view')

      if (wide) await host.press('add-note')
      else await host.shortcut('n')
      expect(has('aiming')).toBe(true)
      if (wide) expect(text('panel-title')).toBe('What should change?')
      await write('Smaller')
      if (wide) expect(text('panel-title')).toBe('Notes for round 5')
      expect(has('question-n2')).toBe(false)
      await host.press('cancel')
      expect(has('aiming')).toBe(true)
      await host.press('stop')

      expect(text('panel-title')).toBe('2 screens changed')
      expect(text('question-n2')).toBe(ASKED)
      expect(has('reply-n2')).toBe(true)
      expect(read()).toEqual([])
      if (wide) expect(host.prop('surface', 'view')).toEqual(view)
      // The screen of the answer that is read again is over it.
      else expect(host.prop('surface', 'view')).toMatchObject({ boards: ['pay'] })

      await open(asks(), env)
      expect(text('panel-title')).toBe('2 screens changed')
    })
    it(`leave what was written to be sent in sight, on ${where}`, async () => {
      const w = await fresh(asks(), env)
      if (env === PHONE) await host.shortcut('n')
      else await host.press('add-note')
      await write('Smaller')
      await host.press('add')
      await settle()
      await host.press('stop')
      expect(text('panel-title')).toBe('2 screens changed')
      expect(text('unsent-words')).toBe('1 note, not sent')
      const said = words(host)
      if (env !== PHONE) expect(said.indexOf('1 note, not sent')).toBeLessThan(said.indexOf(ASKED))
      expect(read()).toEqual([])

      await host.press('see-unsent')
      expect(words(host)).toContain('Smaller')
      expect(has('question-n2')).toBe(false)
      if (env !== PHONE) await host.press('stop')
      await host.press('send')
      await settle()
      expect(w.canvases[0].rounds[4].notes.map((n) => n.words)).toEqual(['Smaller'])
      expect(read()).toEqual([{ canvas_id: 'checkout', seen_round: 4 }])
    })
  }
  it('stay when the notes couldn’t be sent', async () => {
    const w = asks()
    w.canvases[0].drafts = unsent()
    w.broken = { 'canvas::notes::send': { code: 'timeout', message: 'x' } }
    await fresh(w, DESKTOP)
    await host.press('send')
    await settle()
    expect(read()).toEqual([])
    expect(text('panel-title')).toBe('2 screens changed')
  })
  it('come up once the person stops writing, when the round is done meanwhile, and the surface goes there then', async () => {
    const w = await fresh(only(checkout('sent')), DESKTOP)
    await host.press('add-note')
    await write('The total first')
    const view = host.prop('surface', 'view')
    ends(w, 'checkout', { addr: 'co-addr', pay: 'co-pay' })
    await changed(host, 'checkout', 'round')
    expect(host.prop('words', 'value')).toBe('The total first')
    expect(host.prop('surface', 'view')).toEqual(view)
    await host.press('cancel')
    await host.press('stop')
    expect(text('panel-title')).toBe('2 screens changed')
    expect(host.prop('surface', 'view')).not.toEqual(view)
  })
  it('don’t move the surface when the canvas changes under them', async () => {
    const w = await fresh(asks(), PHONE)
    await host.press('next')
    const view = host.prop('surface', 'view')
    w.canvases[0].title = 'Checkout, shorter'
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout')
    expect(text('which-round')).toBe('Round 4 · 2 of 3')
    expect(host.prop('surface', 'view')).toEqual(view)
  })

  for (const [where, env] of WIDE) {
    it(`open again by the round, and close, on ${where}`, async () => {
      const w = await fresh(asks(), env)
      const view = host.prop('surface', 'view')
      // Looked at for the first time: only "Looks good" says that they were read.
      await host.press('round-4')
      expect(text('panel-title')).toBe('2 screens changed')
      await host.press('good')
      expect(text('panel-title')).toBe('What should change?')
      expect(has('good')).toBe(false)
      await host.shortcut('0')
      expect(host.prop('surface', 'view')).toEqual({ all: true })

      await host.press('round-4')
      await settle()
      expect(text('panel-title')).toBe('2 screens changed')
      expect(text('answer-n1')).toBe('The street comes from the postcode now. Seven fields became three.')
      expect(text('question-n2')).toBe(ASKED)
      expect(host.prop('surface', 'view')).toEqual(view)
      await host.hold('hold', 'start')
      expect(files('addr')).toContain('co-addr1-')
      await host.hold('hold', 'release')
      expect(files('addr')).toContain('co-addr-')
      await host.press('round-4')
      expect(text('panel-title')).toBe('What should change?')

      await host.press('round-4')
      await host.press('good')
      expect(text('panel-title')).toBe('What should change?')
      expect(read()).toEqual([{ canvas_id: 'checkout', seen_round: 4 }])

      await open(w, env)
      expect(text('panel-title')).toBe('What should change?')
      await host.press('round-4')
      await settle()
      expect(text('question-n2')).toBe(ASKED)
    })
    it(`open from an earlier round, and stay through a note that is begun, on ${where}`, async () => {
      await fresh(asks({}, 4), env)
      await host.press('round-2')
      await settle()
      expect(text('panel-title')).toBe('As it was after round 2')
      await host.press('round-4')
      await settle()
      expect(text('panel-title')).toBe('2 screens changed')
      await host.press('add-note')
      await write('Smaller')
      await host.press('cancel')
      await host.press('stop')
      expect(text('panel-title')).toBe('2 screens changed')
      await host.press('round-2')
      await host.press('now')
      expect(text('panel-title')).toBe('2 screens changed')
    })
  }
  it('of one that was opened again go when the next one is sent', async () => {
    const w = asks({}, 4)
    w.canvases[0].drafts = unsent()
    await fresh(w, DESKTOP)
    await host.press('round-4')
    await settle()
    expect(host.prop('round-4', 'selected')).toBe(true)
    expect(host.prop('round-next', 'selected')).toBe(false)
    // The round to be shows its notes, and may be left again.
    await host.press('round-next')
    expect(text('panel-title')).toBe('Notes for round 5')
    await host.press('stop')
    await host.press('send')
    await settle()
    expect(text('panel-title')).toBe('Your notes are with Checkout redesign')
    ends(w, 'checkout', { addr: 'co-addr', pay: 'co-pay' })
    await changed(host, 'checkout', 'round')
    expect(text('panel-line')).toMatch(/^Round 5/)
    await host.press('good')
    expect(text('panel-title')).toBe('What should change?')
  })
  it('of one that was opened again go when an earlier round is brought back', async () => {
    await fresh(asks({}, 4), DESKTOP)
    await host.press('round-4')
    await settle()
    await host.press('round-2')
    await settle()
    await host.press('bring-back')
    await changed(host, 'checkout')
    expect(text('panel-title')).toBe('What should change?')
  })
})

describe('what the agent asked', () => {
  for (const [where, env] of ALL) {
    it(`waits until it is answered, on ${where}`, async () => {
      const w = await fresh(asks({}, 4), env)
      const calm = env === PHONE ? 'All screens' : 'What should change?'
      expect(text('panel-title')).toBe(calm)
      expect(text('asks-words')).toBe(ASKED)
      expect(text('asks-more')).toBe('Asked in round 4')
      await host.press('answer-it')
      expect(has('asks')).toBe(false)
      expect(words(host)).toContain(ASKED)
      await host.press('cancel')
      expect(text('asks-words')).toBe(ASKED)

      await host.press('answer-it')
      await host.type('words', 'Move them last')
      await host.press('add')
      await settle()
      expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Move them last', reply_to: 'n2' })
      expect(has('asks')).toBe(false)
      await open(w, env)
      expect(has('asks')).toBe(false)

      // Taken off by somebody: it is asked still.
      w.canvases[0].drafts = []
      await changed(host, 'checkout', 'notes')
      expect(text('asks-words')).toBe(ASKED)
    })
    it(`is there after “Looks good”, and once the app was closed, on ${where}`, async () => {
      const w = await fresh(asks(), env)
      while (has('next')) await host.press('next')
      await host.press('good')
      expect(text('asks-words')).toBe(ASKED)
      expect(host.prop('asks-words', 'maxLines')).toBe(env === PHONE ? 2 : 3)
      await open(w, env)
      expect(text('asks-words')).toBe(ASKED)
      // The rest that was said is one tap away.
      await host.press('asks-words')
      await settle()
      if (env === PHONE) expect(top()).toMatchObject({ name: 'round', params: { round: 4, board: 'pay' } })
      else expect(text('question-n2')).toBe(ASKED)
    })
    it(`is over when notes are sent, on ${where}`, async () => {
      const w = asks({}, 4)
      w.canvases[0].drafts = unsent()
      await fresh(w, env)
      expect(has('asks')).toBe(true)
      await host.press('send')
      await settle()
      expect(has('asks')).toBe(false)
      ends(w, 'checkout', { addr: 'co-addr' })
      await changed(host, 'checkout', 'round')
      while (has('next')) await host.press('next')
      await host.press('good')
      expect(has('asks')).toBe(false)
    })
  }
  it('is the first of them, with how many there are', async () => {
    const w = await fresh(asks({ 0: 'And the old link?', 2: 'In reais too?' }, 4), PHONE)
    expect([text('asks-words'), text('asks-more')]).toEqual(['And the old link?', 'Asked in round 4 · 2 others'])
    await host.press('answer-it')
    await host.type('words', 'It goes to the new page')
    await host.press('add')
    await settle()
    expect([text('asks-words'), text('asks-more')]).toEqual([ASKED, 'Asked in round 4 · 1 other'])
    expect(w.canvases[0].drafts).toHaveLength(1)
  })
  it('is not lost by a round in which nothing was drawn or said', async () => {
    const w = asks({}, 5)
    const { before: _, ...last } = w.canvases[0].rounds[3]
    const scene = w.canvases[0].scene
    w.canvases[0].rounds.push({ ...last, round: 5, kind: 'conversation', notes: [], before: scene, after: scene })
    await fresh(w, DESKTOP)
    expect(text('asks-more')).toBe('Asked in round 4')
  })
  it('is not lost by handing the canvas over, which stops the round', async () => {
    const w = asks({}, 4)
    w.canvases[0].rounds[3].status = 'stopped'
    await fresh(w, DESKTOP)
    expect(text('asks-words')).toBe(ASKED)
    await host.press('round-4')
    await settle()
    expect(text('question-n2')).toBe(ASKED)
  })
  it('is asked of the worker once, however often the canvas changes', async () => {
    const w = await fresh(asks({}, 4), DESKTOP)
    for (let i = 1; i < 4; i++) {
      w.canvases[0].updated += 1_000
      await changed(host, 'checkout')
    }
    expect(called(host, 'canvas::rounds::get')).toHaveLength(1)
  })
  it('is over with the answer, before its round is read again', async () => {
    const hold = new Held(['canvas::rounds::get'])
    host = await app(asks({}, 4), { env: DESKTOP, hold })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await hold.let(host, 'canvas::rounds::get')
    await host.press('answer-it')
    await host.type('words', 'Move them last')
    await host.press('add')
    await settle()
    expect(words(host)).toContain('Move them last')
    expect(has('asks')).toBe(false)
  })
  it('is said on a fold that stands on the table too, with its answer below', async () => {
    host = undefined as never
    const w = asks({}, 4)
    host = await app(w, { env: { ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } } as never })
    await host.mount('play', { id: 'checkout', board: 'pay' } as never)
    await host.tick(300)
    expect(text('asks-words')).toBe(ASKED)
    await host.press('answer-it')
    expect(host.prop('words', 'placeholder')).toBe('Your answer')
    await host.type('words', 'Move them last')
    await host.press('add')
    await settle()
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Move them last', reply_to: 'n2' })
    expect(has('asks')).toBe(false)
  })
})

describe('what is asked while the round is drawn', () => {
  it('is said once below the fold: beside its note', async () => {
    const w = only(checkout('sent'))
    Object.assign(w.canvases[0].rounds[3].notes[0], { state: 'asked', question: ASKED })
    host = await app(w, { env: { ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } } as never })
    await host.mount('play', { id: 'checkout', board: 'pay' } as never)
    await host.tick(300)
    expect(words(host).filter((one) => one === ASKED)).toHaveLength(1)
    expect(has('asks')).toBe(false)
  })
})

describe('the button that adds, on a computer', () => {
  // The desktop draws "Ctrl+Enter" in it.
  it('says all of its words', async () => {
    const w = asks({}, 4)
    w.canvases[0].drafts = unsent()
    await fresh(w, DESKTOP)
    await host.press('answer-it')
    expect(text('add')).toBe('Add answer')
    await host.press('cancel')
    await host.press('add-note')
    await write('Smaller')
    expect(text('add')).toBe('Add note')
    await host.press('cancel')
    await host.open('surface', 'next-n1')
    expect(text('add')).toBe('Save note')
  })
})

describe('the round on a page of its own, long after it was looked at', () => {
  async function page(name: string, params: object, w: World, env: object) {
    host = await app(w, { env })
    await host.mount(name, { id: 'checkout', ...params } as never)
    await host.tick(300)
  }
  const BOOK = { ...FOLD, posture: 'book', hinge: { at: 353, size: 0 } } as never
  for (const [where, env] of [...ALL, ['a fold half closed', BOOK]] as const)
    it(`has the answers, and the question first, on ${where}`, async () => {
      await page('rounds', {}, asks({}, 4), env)
      // The second note asks: its screen is the one that is shown.
      expect(text('picked')).toBe('Payment')
      expect(text('question-n2')).toBe(ASKED)
      await host.press('open-round')
      expect(top()).toMatchObject({ name: 'round', params: { round: 4, board: 'pay' } })
      host.dispose()

      await page('round', { round: 4 }, asks({}, 4), env)
      expect(text('question-n2')).toBe(ASKED)
      await host.press('reply-n2')
      expect(top()).toMatchObject({ name: 'canvas', params: { board: 'pay' } })
      host.dispose()

      await page('round', { round: 4, board: 'addr' }, asks({}, 4), env)
      expect(words(host)).toContain('The street comes from the postcode now. Seven fields became three.')
    })
  for (const [where, env] of ALL)
    it(`says what is about no screen of it, on ${where}`, async () => {
      const w = asks({}, 4)
      Object.assign(w.canvases[0].rounds[3].notes[1], { board: undefined, x: undefined, y: undefined })
      await page('rounds', {}, w, env)
      expect(text('question-n2')).toBe(ASKED)
      host.dispose()
      await page('round', { round: 4, board: 'addr' }, w, env)
      expect(text('question-n2')).toBe(ASKED)
      expect(host.prop('compare', 'pins')).toHaveLength(1)
      host.dispose()

      // Nothing was drawn: there is only what was said.
      const [, , , round] = w.canvases[0].rounds
      round.before = w.canvases[0].scene
      round.after = w.canvases[0].scene
      for (const name of ['rounds', 'round']) {
        await page(name, { round: 4 }, w, env)
        expect(has('no-change')).toBe(true)
        expect(text('question-n2')).toBe(ASKED)
        await host.press('reply-n2')
        expect(top()).toMatchObject({ name: 'canvas' })
        if (name === 'rounds') host.dispose()
      }
    })
})
