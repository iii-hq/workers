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
      if (env === DESKTOP) expect(host.prop('surface', 'view')).toEqual(view)
      // The screen of the answer that is read again is over it.
      if (!wide) expect(host.prop('surface', 'view')).toMatchObject({ boards: ['pay'] })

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
      expect(host.prop('asks-words', 'maxLines')).toBe(env === PHONE ? 3 : 8)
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
  it('is asked of the worker again only when something changed', async () => {
    const w = await fresh(asks({}, 4), DESKTOP)
    for (let i = 1; i < 4; i++) await changed(host, 'checkout', 'pictures')
    expect(called(host, 'canvas::get').length).toBeGreaterThan(1)
    expect(called(host, 'canvas::rounds::get')).toHaveLength(1)
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout')
    expect(called(host, 'canvas::rounds::get')).toHaveLength(2)
  })
  const ON_THE_TABLE = { ...FOLD, posture: 'tabletop', hinge: { at: 414, size: 24 } } as never
  for (const [where, env] of [...ALL, ['a fold on the table', ON_THE_TABLE]] as const)
    it(`is there as the agent puts it by now, once its round was over, on ${where}`, async () => {
      host = undefined as never
      const w = asks({}, 4)
      host = await app(w, { env })
      const params = { id: 'checkout', ...(env === ON_THE_TABLE ? { board: 'pay' } : {}) }
      await host.mount(env === ON_THE_TABLE ? 'play' : 'canvas', params as never)
      await host.tick(300)
      expect(text('asks-words')).toBe(ASKED)
      const [first, second] = w.canvases[0].rounds[3].notes
      const says = async (what: object, of = second) => {
        Object.assign(of, what)
        w.canvases[0].updated += 1_000
        await changed(host, 'checkout', 'notes')
      }
      await says({ question: 'Keep the saving beside Pix, with its price?' })
      expect(text('asks-words')).toBe('Keep the saving beside Pix, with its price?')
      // It needs no answer after all, and another one does.
      await says({ state: 'done', question: undefined })
      expect(has('asks')).toBe(false)
      await says({ state: 'asked', question: 'And for who has no postcode?' }, first)
      expect(text('asks-words')).toBe('And for who has no postcode?')
    })
  const LATER = 'Keep the saving beside Pix, with its price?'
  for (const [where, env] of [...ALL, ['a fold on the table', ON_THE_TABLE]] as const) {
    const start = async (w: World, storage?: object) => {
      host = await app(w, { env, ...(storage ? { storage: storage as never } : {}) })
      const isTable = env === ON_THE_TABLE
      await host.mount(isTable ? 'play' : 'canvas', { id: 'checkout', ...(isTable ? { board: 'pay' } : {}) } as never)
      await host.tick(300)
      if (isTable) await host.emit('words', 'focus', [true])
    }
    const says = async (w: World, what: object) => {
      Object.assign(w.canvases[0].rounds[3].notes[1], what)
      w.canvases[0].updated += 1_000
      await changed(host, 'checkout', 'notes')
    }
    it(`stands over the answer as the agent puts it by now, on ${where}`, async () => {
      const w = asks({}, 4)
      await start(w)
      if (env === ON_THE_TABLE) await host.emit('words', 'focus', [false])
      await host.press('answer-it')
      if (env === ON_THE_TABLE) await host.emit('words', 'focus', [true])
      expect(text('asked')).toBe(ASKED)
      // Nothing is said yet, then something is: the field and its words are the same.
      const field = host.find('words').id
      await says(w, { question: LATER })
      expect([text('asked'), host.prop('words', 'placeholder')]).toEqual([LATER, 'Your answer'])
      await host.type('words', 'With its price')
      await says(w, { question: ASKED })
      expect([text('asked'), host.find('words').id, host.prop('words', 'value')]).toEqual([
        ASKED,
        field,
        'With its price',
      ])
      await host.tick(500)
      const storage = Object.fromEntries(host.storage)
      host.dispose()

      // It was put otherwise while the app was closed.
      const later = asks({ 1: LATER }, 4)
      await start(later, storage)
      expect([text('asked'), host.prop('words', 'value')]).toEqual([LATER, 'With its price'])
      await host.press('add')
      await settle()
      // The answer that waits to be sent is changed: it still says to what.
      if (env === PHONE) await host.press('drafts')
      if (env === ON_THE_TABLE) await host.emit('words', 'focus', [false])
      await host.press({ text: 'With its price' })
      if (env === ON_THE_TABLE) await host.emit('words', 'focus', [true])
      expect([text('asked'), host.prop('words', 'placeholder')]).toEqual([LATER, 'Your answer'])
      expect(called(host, 'canvas::notes::add')).toEqual([expect.objectContaining({ reply_to: 'n2' })])
    })
    it(`is a note there once the agent asks it no more, on ${where}`, async () => {
      const w = asks({}, 4)
      const { board, x, y } = w.canvases[0].rounds[3].notes[1]
      await start(w)
      if (env === ON_THE_TABLE) await host.emit('words', 'focus', [false])
      await host.press('answer-it')
      if (env === ON_THE_TABLE) await host.emit('words', 'focus', [true])
      await host.type('words', 'With its price')
      const field = host.find('words').id
      await says(w, { state: 'done', question: undefined })
      // What is seen and what is sent are the same: no question, the words, and a note at that place.
      expect([host.find('words').id, host.prop('words', 'value')]).toEqual([field, 'With its price'])
      expect(host.prop('words', 'placeholder')).not.toBe('Your answer')
      expect(words(host)).not.toContain(ASKED)
      expect(words(host).join(' ')).not.toContain('Add answer')
      await host.press('add')
      await settle()
      const [sent] = called(host, 'canvas::notes::add')
      expect(sent).toMatchObject({ words: 'With its price', board, x, y })
      expect(sent).not.toHaveProperty('reply_to')
      expect(w.canvases[0].drafts.map((one) => one.words)).toEqual(['With its price'])
      expect(host.findAll('words').every((one) => !one.props?.value)).toBe(true)
    })
  }
  it('stays the answer that it is while nobody knows what was asked', async () => {
    const hold = new Held(['canvas::rounds::get'])
    const w = asks({}, 4)
    const { board, x, y } = w.canvases[0].rounds[3].notes[1]
    w.canvases[0].drafts = [{ ...unsent()[0], id: 'mine', words: 'With its price', board, x, y, reply_to: 'n2' }]
    host = await app(w, { env: DESKTOP, hold })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press({ text: 'With its price' })
    expect(host.prop('words', 'placeholder')).toBe('What should change here?')
    // Its round is read by now.
    await hold.let(host, 'canvas::rounds::get')
    await host.tick(300)
    expect([text('asked'), host.prop('words', 'value')]).toEqual([ASKED, 'With its price'])
  })
  it('takes what waits at its place along, when it is asked no more', async () => {
    const w = asks({}, 4)
    // It was asked about all of the screen, where something was begun before.
    Object.assign(w.canvases[0].rounds[3].notes[1], { x: undefined, y: undefined })
    const pick = (args: unknown) =>
      (args as { actions: { label: string }[] }).actions.findIndex((one) => one.label === 'Write a note')
    host = await app(w, { env: DESKTOP, ui: { actionMenu: pick } })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.longPress('surface', 'pay')
    await host.type('words', 'Bigger')
    await host.press('surface', 'cart', 0.5, 0.5)
    await host.press('cancel')
    await host.press('stop')
    expect(has('go-on')).toBe(true)
    await host.press('answer-it')
    await host.type('words', 'With its price')
    Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'done', question: undefined })
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout', 'notes')
    expect(host.prop('words', 'value')).toBe('Bigger\nWith its price')
    await host.press('add')
    await settle()
    expect(w.canvases[0].drafts.map((one) => one.words)).toEqual(['Bigger\nWith its price'])
    expect([has('words'), has('go-on')]).toEqual([false, false])
  })
  it('goes on with an answer that was put aside, as it is by then', async () => {
    const w = asks({}, 4)
    await fresh(w, DESKTOP)
    await host.press('answer-it')
    await host.type('words', 'With its price')
    await host.press('surface', 'cart', 0.5, 0.5)
    expect(text('asked')).toBe('What should change here?')
    Object.assign(w.canvases[0].rounds[3].notes[1], { question: LATER })
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout', 'notes')
    await host.press('go-on')
    expect([text('asked'), host.prop('words', 'value')]).toEqual([LATER, 'With its price'])
    // The agent needs no answer any more: what is written there is a note.
    Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'done', question: undefined })
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout', 'notes')
    expect([text('asked'), host.prop('words', 'value')]).toEqual(['What should change here?', 'With its price'])
  })
  it('is there as it was while its note isn’t: before the round is read, and in the next one', async () => {
    const hold = new Held(['canvas::rounds::get'])
    const w = asks({}, 4)
    host = await app(w, { env: DESKTOP, hold })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await hold.let(host, 'canvas::rounds::get')
    await host.press('answer-it')
    await host.type('words', 'With its price')
    const last = w.canvases[0].rounds[3]
    w.canvases[0].rounds.push({ ...last, round: 5, status: 'drawing', notes: [], done_at: undefined, after: null })
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout', 'round')
    expect([text('panel-title'), text('asked'), host.prop('words', 'placeholder')]).toEqual([
      'Drawing round 5',
      ASKED,
      'Your answer',
    ])
  })
  it('stands over the answer to what is asked while the round is drawn, as it is by now', async () => {
    const w = only(checkout('sent'))
    const note = w.canvases[0].rounds[3].notes[0]
    Object.assign(note, { state: 'asked', question: ASKED })
    await fresh(w, DESKTOP)
    await host.press(`reply-${note.id}`)
    expect(text('asked')).toBe(ASKED)
    Object.assign(note, { question: LATER })
    w.canvases[0].updated += 1_000
    await changed(host, 'checkout', 'notes')
    expect(text('asked')).toBe(LATER)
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

describe('answering on a fold that stands on the table', () => {
  const TABLE = { ...FOLD, width: 882, height: 851, posture: 'tabletop', hinge: { at: 414, size: 24 } }
  async function table(w: World, board: string, env: object = TABLE) {
    host = await app(w, { env } as never)
    await host.mount('play', { id: 'checkout', board } as never)
    await host.tick(300)
  }
  const plays = () => (host.prop('page', 'src') as { key: string }).key
  const field = () => host.find('words').id
  it('plays the screen that is asked about, and has the keyboard', async () => {
    await table(asks({}, 4), 'cart')
    expect(plays()).toMatch(/^co-cart/)
    const words = field()
    await host.press('answer-it')
    expect(plays()).toMatch(/^co-pay/)
    // The field is the one that was there: nothing takes the focus back.
    expect(field()).toBe(words)
    expect(host.focusRequests).toEqual([{ node: words, focused: true }])
    await host.emit('words', 'focus', [true])
    // What is answered stands over it.
    expect(has('asked')).toBe(true)
    expect([text('asked'), host.prop('asked', 'maxLines'), host.prop('words', 'placeholder')]).toEqual([
      ASKED,
      1,
      'Your answer',
    ])
    await host.type('words', 'Beside it')
    await host.press('add')
    await settle()
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Beside it', reply_to: 'n2', board: 'pay' })
    expect(has('asked')).toBe(false)
  })
  it('doesn’t begin the screen again that plays already', async () => {
    await table(asks({}, 4), 'pay')
    const page = host.find('page').id
    await host.press('answer-it')
    expect(host.find('page').id).toBe(page)
    expect(host.focusRequests).toHaveLength(1)
  })
  it('stays where it is when that one can’t be played, or is no longer there', async () => {
    for (const board of ['gone', null]) {
      const w = asks({}, 4)
      Object.assign(w.canvases[0].rounds[3].notes[1], { board })
      await table(w, 'cart')
      await host.press('answer-it')
      expect(plays()).toMatch(/^co-cart/)
      expect([host.focusRequests.length, host.prop('words', 'placeholder')]).toEqual([1, 'Your answer'])
      host.dispose()
    }
    await table(asks({}, 4), 'cart')
  })
  it('stays where it is while that one is drawn again, and says which one it is', async () => {
    const w = only(checkout('sent'))
    const note = w.canvases[0].rounds[3].notes[0]
    Object.assign(note, { state: 'asked', question: ASKED, board: 'pay' })
    await table(w, 'cart')
    await host.press(`reply-${note.id}`)
    await host.type('words', 'Beside it')
    expect(plays()).toMatch(/^co-cart/)
    expect(host.prop('words', 'hint')).toBe('On Payment')
    // The question says it over the keyboard, which leaves no room for both.
    await host.emit('words', 'focus', [true])
    expect([has('asked'), host.prop('words', 'hint') ?? null]).toEqual([true, null])
  })
  it('does so for what is asked while the round is drawn', async () => {
    const w = only(checkout('sent'))
    const note = w.canvases[0].rounds[3].notes[0]
    Object.assign(note, { state: 'asked', question: ASKED, board: 'done' })
    await table(w, 'cart')
    await host.press(`reply-${note.id}`)
    expect(plays()).toMatch(/^co-done/)
    expect(host.focusRequests).toHaveLength(1)
  })
  it('has the keyboard for a note that is changed, and for words that wait', async () => {
    const w = asks({}, 4)
    w.canvases[0].drafts = unsent()
    await table(w, 'pay')
    const words = field()
    await host.press({ text: checkout('draft').drafts[0].words })
    expect(host.focusRequests).toEqual([{ node: words, focused: true }])
    host.dispose()

    // Begun on the surface, and left there.
    host = await app(w, { env: TABLE } as never)
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('add-note')
    await host.press('surface', 'cart', 0.5, 0.5)
    await host.type('words', 'The total first')
    await host.press('surface', 'addr', 0.5, 0.5)
    await host.press('cancel')
    await host.press('stop')
    await host.mount('play', { id: 'checkout', board: 'pay' } as never)
    await host.tick(300)
    // The canvas under it has a field for them too: the one that is seen has the keyboard.
    const before = host.focusRequests.length
    await host.press(host.findAll('go-on')[1].id)
    const [, seen] = host.findAll('words')
    expect(seen.props?.value).toBe('The total first')
    expect(host.focusRequests.slice(before)).toEqual([{ node: seen.id, focused: true }])
    // Also for another place, once both have their fields.
    const asked = host.focusRequests.length
    const draft = checkout('draft').drafts[0].words
    await host.press(host.findAll({ text: draft }).slice(-1)[0].id)
    const fields = host.findAll('words')
    expect(fields.map((one) => one.props?.value)).toEqual([draft, draft])
    expect(host.focusRequests.slice(asked)).toEqual([{ node: fields[1].id, focused: true }])
  })
  it('has only the end of a long one that asks, whole or with "…"', async () => {
    const LONG = 'I left the saving beside Pix, as it was, since the total stands under it. Should it go there as well?'
    await table(asks({ 1: LONG }, 4), 'pay')
    await host.press('answer-it')
    await host.emit('words', 'focus', [true])
    expect(text('asked')).toBe('Should it go there as well?')
    await host.emit('words', 'focus', [false])
    expect([has('asked'), text('asks-words')]).toEqual([false, LONG])
  })
  it('says nothing over the field on a phone, which has no room for it, nor over a note', async () => {
    await table(asks({}, 4), 'pay', { ...PHONE, posture: 'tabletop', hinge: { at: 420, size: 0 } })
    await host.press('answer-it')
    await host.emit('words', 'focus', [true])
    expect([has('asked'), host.prop('words', 'placeholder')]).toEqual([false, 'Your answer'])
    host.dispose()
    await table(asks({}, 4), 'pay')
    await host.emit('words', 'focus', [true])
    await host.type('words', 'Smaller')
    expect(has('asked')).toBe(false)
  })
})

describe('a question that is about what was said before it', () => {
  const [FIRST, THEN] = ['Can we ask for the email as well?', 'And should it be required?']
  for (const [where, env] of ALL)
    it(`is said with that, on ${where}`, async () => {
      await fresh(asks({ 1: `I left the phone number as it was, over the name. ${FIRST} ${THEN}` }, 4), env)
      expect(text('asks-words')).toContain(`${FIRST} ${THEN}`)
    })
  it('has it on a phone too when only letters of the usual size leave room for both', async () => {
    const FIRST = 'Can we ask for the phone number as well, for the courier?'
    await fresh(asks({ 1: `I left the name as it was, over the postcode. ${FIRST} ${THEN}` }, 4), PHONE)
    expect(text('asks-words')).toBe(`${FIRST} ${THEN}`)
  })
  it('has the lines it needs beside a canvas', async () => {
    const LONG = 'Can people leave the car there while the bike is with you, or only for a few minutes?'
    await fresh(asks({ 1: LONG }, 4), FOLD)
    expect([text('asks-words'), host.prop('asks-words', 'maxLines')]).toEqual([LONG, 8])
    // Under one it ends in "…", and a tap opens its round.
    await fresh(asks({ 1: LONG }, 4), PHONE)
    expect([text('asks-words'), host.prop('asks-words', 'maxLines')]).toEqual([LONG, 3])
    await host.press('asks-words')
    expect(top()).toMatchObject({ name: 'round', params: { round: 4, board: 'pay' } })
  })
  it('has no number beside the notes for the next round, which have their own', async () => {
    const w = asks({}, 4)
    w.canvases[0].drafts = unsent()
    await fresh(w, DESKTOP)
    const pins = host.findAll({ type: 'Pin' }).map((pin) => [pin.props?.state ?? 'draft', pin.props?.n ?? null])
    expect(pins).toEqual([
      ['waiting', null],
      ['draft', 1],
      ['draft', 2],
    ])
  })
})

describe('the way to answer', () => {
  type Seen = [x: number, y: number, w: number, h: number, zoom: number]
  const boards = () => host.prop('surface', 'boards') as { id: string; x: number; y: number; w: number; h: number }[]
  const pay = () => boards().find((b) => b.id === 'pay') as { x: number; y: number; w: number; h: number }
  /** The surface rests with the place that is asked about (0.5, 0.3 of the screen) at this height of it. */
  const rests = async (at: number, h = 1500): Promise<Seen> => {
    const { x, y, w, h: tall } = pay()
    const note = checkout('done').rounds[3].notes[1]
    const seen: Seen = [x - 100, y + (note.y ?? 0) * tall - at * h, w + 200, h, 0.5]
    await host.region('surface', seen)
    return seen
  }
  it('goes close to the screen on a phone, as a note does', async () => {
    await fresh(asks({}, 4), PHONE)
    await host.region('surface', [5000, 5000, 780, 900, 0.5])
    await host.press('answer-it')
    const view = host.prop('surface', 'view') as { x: number; y: number; w: number; h: number; pad: number }
    const { x, y, w, h } = pay()
    expect(view).toMatchObject({ x: x - 16, w: w + 32, pad: 0 })
    const spot = y + (checkout('done').rounds[3].notes[1].y ?? 0) * h
    expect(view.y).toBeLessThan(spot)
    expect(view.y + view.h).toBeGreaterThan(spot)
    expect(host.prop('surface', 'selected')).toBe('pay')
    // As it does for a note that is written there.
    await host.press('cancel')
    await host.shortcut('n')
    await host.press('surface', 'pay', 0.5, checkout('done').rounds[3].notes[1].y ?? 0)
    expect(host.prop('surface', 'view')).toEqual(view)
  })
  // Where a keyboard comes with the field: keyboard.test.ts.
  it('brings the screen into view when it isn’t, on a computer', async () => {
    await fresh(asks({}, 4), DESKTOP)
    await host.region('surface', [5000, 5000, 1000, 1500, 0.5])
    await host.press('answer-it')
    expect(host.prop('surface', 'view')).toEqual({ boards: ['pay'], pad: 40 })
    await host.press('cancel')

    // One that is seen stays where it is.
    await host.shortcut('0')
    for (const at of [0.5, 0.9]) {
      await rests(at)
      await host.press('answer-it')
      expect(host.prop('surface', 'view')).toEqual({ all: true })
      await host.press('cancel')
    }
  })
  it('does the same for one that was begun and left', async () => {
    await fresh(asks({}, 4), DESKTOP)
    await host.press('answer-it')
    await host.type('words', 'Move th')
    await host.press('round-2')
    await settle()
    await host.press('now')
    await host.shortcut('0')
    expect(host.prop('surface', 'view')).toEqual({ all: true })
    await host.region('surface', [5000, 5000, 1000, 1500, 0.5])
    await host.press('go-on')
    expect(host.prop('words', 'value')).toBe('Move th')
    expect(host.prop('surface', 'view')).toEqual({ boards: ['pay'], pad: 40 })
  })
})

describe('the screen that is picked, once there are answers', () => {
  const picked = () => host.prop('surface', 'selected') ?? null
  const boards = ['addr', 'pay', 'pay']
  for (const [where, env] of ALL)
    it(`isn’t the one that was noted last, on ${where}`, async () => {
      const w = only(checkout('calm'))
      await fresh(w, env)
      await host.shortcut('n')
      await host.press('surface', 'addr', 0.5, 0.3)
      await host.type('words', 'Only the postcode')
      await host.press('add')
      await settle()
      await write('Show the Pix price')
      await host.press('add')
      await settle()
      expect(picked()).toBe('pay')
      if (env === PHONE) await host.press('stop')
      await host.press('send')
      await settle()
      ends(w, 'checkout', { addr: 'co-addr', pay: 'co-pay' })
      await changed(host, 'checkout', 'round')
      expect(text('panel-title')).toBe('2 screens changed')
      expect(picked()).toBeNull()
      if (env !== PHONE) return
      await host.press('next')
      expect(picked()).toBeNull()
    })
  it('goes with the note that is read', async () => {
    await fresh(asks(), PHONE)
    await host.press('surface', 'done', 0.5, 0.5)
    expect(picked()).toBe('done')
    await host.press('next')
    expect(picked()).toBe(boards[1])
    // A note was begun on another one, and given up.
    await host.shortcut('n')
    await host.press('surface', 'addr', 0.5, 0.5)
    expect(picked()).toBe('addr')
    await host.press('cancel')
    await host.press('stop')
    expect([text('which-round'), picked()]).toEqual(['Round 4 · 2 of 3', 'pay'])
  })
  it('goes with the one that is opened on the canvas', async () => {
    await fresh(asks(), DESKTOP)
    await host.press('surface', 'pay', 0.5, 0.5)
    await host.open('surface', 'n1')
    expect(picked()).toBe('addr')
  })
  it('stays when the person came for it, until other answers are there', async () => {
    const w = asks()
    await fresh(asks(), PHONE)
    host.dispose()
    host = undefined as never
    await open(w, PHONE, { board: 'pay' })
    expect(picked()).toBe('pay')
    expect(host.prop('surface', 'view')).toMatchObject({ boards: ['pay'] })
    // What is read is of that screen.
    expect(text('which-round')).toBe('Round 4 · 2 of 3')
    await host.shortcut('n')
    await write('Smaller')
    await host.press('add')
    await settle()
    await host.press('stop')
    expect(picked()).toBe('pay')
    await host.press('see-unsent')
    await host.press('send')
    await settle()
    ends(w, 'checkout', { addr: 'co-addr1' })
    await changed(host, 'checkout', 'round')
    expect([picked(), text('panel-title')]).toEqual([null, '1 screen changed'])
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
