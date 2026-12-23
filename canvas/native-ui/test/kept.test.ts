/** What a person can lose, or be told wrong: words typed, notes sent, a library too large to be all there. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP, Held, keys, PHONE, words } from './fake'
import { type Canvas, checkout, large, only, type World, world } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const lastToast = () => host.toasts[host.toasts.length - 1]?.text
const said = () => words(host).join(' | ')
const field = () => (has('words') ? host.prop('words', 'value') : null)
const subtitle = () => host.findAll({ type: 'Page' }).pop()?.props?.subtitle
const pins = () => (host.prop('surface', 'pins') ?? []) as { id: string; board: string; n?: number }[]

async function open(w: World, env: object = DESKTOP, options: object = {}): Promise<World> {
  host = await app(w, { env, ...options })
  await host.mount('canvas', { id: w.canvases[0].id } as never)
  await host.tick(300)
  return w
}
const write = async (text: string, on = 'pay', x = 0.72, y = 0.52) => {
  // It goes on pointing after a note.
  for (const begin of ['note', 'add-note']) if (has(begin)) await host.press(begin)
  await host.press('surface', on, x, y)
  await host.type('words', text)
}

describe('words that were typed', () => {
  for (const [where, env] of [
    ['a computer', DESKTOP],
    ['a phone', PHONE],
  ] as const) {
    it(`wait at their place while another note is taken up, on ${where}`, async () => {
      await open(only(checkout('draft')), env)
      await write('A new thought')
      await host.open('surface', 'n1')
      expect(field()).toBe('Ask only the postcode. The street comes from it.')
      expect(said()).toContain('A new thought | Not finished, Payment')
      await host.press('go-on')
      expect(field()).toBe('A new thought')
      // Nothing was changed in the other one: nothing of it waits.
      expect(has('waits')).toBe(false)
      await host.press('add')
      expect(called(host, 'canvas::notes::add')).toEqual([
        { canvas_id: 'checkout', words: 'A new thought', board: 'pay', x: 0.72, y: 0.52 },
      ])
    })
    it(`have a place each, on ${where}`, async () => {
      await open(only(checkout('draft')), env)
      await write('The first')
      await host.press('surface', 'addr', 0.2, 0.3)
      if (field() === null || field() !== '') await write('', 'addr', 0.2, 0.3)
      expect(field()).toBe('')
      await host.type('words', 'The second')
      const first = pins().find((p) => p.id.startsWith('at pay'))
      expect(first).toMatchObject({ board: 'pay' })
      await host.open('surface', first?.id as string)
      expect(field()).toBe('The first')
      await host.open('surface', pins().find((p) => p.id.startsWith('at addr'))?.id as string)
      expect(field()).toBe('The second')
    })
  }
  it('stay in the field when the note key ends the pointing', async () => {
    await open(only(checkout('draft')))
    await write('Half of a thought')
    await host.shortcut('n')
    await host.tick(500)
    expect(field()).toBe('Half of a thought')
    expect(host.prop('surface', 'mode')).toBe('browse')
  })
  it('stay in the field when Escape ends the pointing', async () => {
    await open(only(checkout('draft')))
    await write('Half of a thought')
    await host.escape('surface')
    expect(field()).toBe('Half of a thought')
    expect(host.prop('surface', 'mode')).toBe('browse')
  })
  it('wait when they answer a question of the agent, with the question', async () => {
    const w = only(checkout('done'))
    Object.assign(w.canvases[0].rounds[3].notes[1], { state: 'asked', answer: undefined, question: 'With VAT?' })
    await open(w)
    await host.press('reply-n2')
    await host.type('words', 'With VAT, and')
    await write('Keep the Pix price', 'addr')
    expect(said()).toContain('With VAT, and | Not finished, Payment')
    await host.press('go-on')
    expect(field()).toBe('With VAT, and')
    expect(said()).toContain('With VAT?')
    expect(said()).toContain('Keep the Pix price | Not finished, Address')
    await host.press('add')
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'With VAT, and', reply_to: 'n2' })
  })
  it('wait while a round goes out, or an earlier one is looked at', async () => {
    await open(only(checkout('draft')))
    await write('Not for this round')
    await host.press('round-1')
    await host.press('now')
    expect(said()).toContain('Not for this round')
    await host.press('go-on')
    await host.press('send')
    await host.settle()
    expect(called(host, 'canvas::notes::send')).toHaveLength(1)
    expect(said()).toContain('Not for this round | Not finished, Payment')
  })
  it('are all on the device, and there again', async () => {
    const w = await open(only(checkout('draft')))
    await write('The first')
    await host.open('surface', 'n1')
    await host.type('words', 'Ask nothing')
    await host.tick(500)
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    await open(w, PHONE, { storage })
    expect(field()).toBe('Ask nothing')
    expect(said()).toContain('The first')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::edit')).toEqual([{ canvas_id: 'checkout', note: 'n1', words: 'Ask nothing' }])
  })
  it('go only with Cancel, or when nothing is left of them', async () => {
    await open(only(checkout('draft')))
    await write('A')
    await host.press('cancel')
    expect(has('waits')).toBe(false)
    await write('B')
    await host.type('words', '')
    await host.open('surface', 'n1')
    await host.press('cancel')
    expect(has('waits')).toBe(false)
    await host.tick(500)
    expect(host.storage.has('note checkout')).toBe(false)
  })
  it('are a note of their own when the one they change was sent meanwhile', async () => {
    const w = await open(only(checkout('draft')))
    await host.open('surface', 'n1')
    await host.type('words', 'Only the postcode, please')
    w.canvases[0].drafts = w.canvases[0].drafts.filter((n) => n.id !== 'n1')
    await changed(host, 'checkout', 'notes')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::edit')).toEqual([])
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Only the postcode, please', board: 'addr' })
  })
  it('go on when more is typed while the note is kept', async () => {
    const hold = new Held(['canvas::notes::add'])
    const w = await open(only(checkout('draft')), DESKTOP, { hold })
    await write('Smaller')
    await host.press('add')
    await host.type('words', 'Smaller, and lower')
    await hold.let(host, 'canvas::notes::add')
    expect(field()).toBe('Smaller, and lower')
    await host.press('add')
    await host.settle()
    expect(w.canvases[0].drafts.map((n) => n.words)).toContain('Smaller, and lower')
    expect(w.canvases[0].drafts).toHaveLength(3)
  })
  it('are shown, and can be copied, when the canvas is gone', async () => {
    const w = await open(only(checkout('draft')))
    await write('Keep the coupon field')
    w.canvases = []
    await changed(host, 'checkout', 'canvas')
    expect(has('gone')).toBe(true)
    expect(said()).toContain('Keep the coupon field')
    await host.press('copy-words')
    expect(host.clipboard.join()).toContain('Keep the coupon field')
    expect(host.clipboard.join()).toContain('Ask only the postcode')
  })
})

describe('the key that sends', () => {
  it('sends with the focus nowhere, and not from the words to find', async () => {
    await open(only(checkout('draft')))
    await host.emit('find', 'focus', [true])
    await host.type('find', 'cart')
    await host.shortcut('mod+enter')
    expect(called(host, 'canvas::notes::send')).toHaveLength(0)
    await host.emit('find', 'focus', [false])
    await host.shortcut('mod+enter')
    await host.settle()
    expect(called(host, 'canvas::notes::send')).toHaveLength(1)
  })
  it('adds the note that is written, and sends nothing', async () => {
    await open(only(checkout('draft')))
    await write('One more')
    await host.shortcut('mod+enter')
    await host.settle()
    expect(called(host, 'canvas::notes::add')).toHaveLength(1)
    expect(called(host, 'canvas::notes::send')).toHaveLength(0)
  })
})

describe('an answer that was lost', () => {
  it('is looked for: notes that went are not said to have failed', async () => {
    const w = await open(only(checkout('draft'), { lost: new Set(['canvas::notes::send']) }), PHONE)
    await host.press('send')
    await host.settle()
    expect(w.canvases[0].rounds).toHaveLength(4)
    expect(host.toasts.filter((t) => t.kind === 'error')).toEqual([])
    expect(has('send')).toBe(false)
  })
  it('and when they didn’t go it says so, and they are still there', async () => {
    const w = await open(only(checkout('draft')), PHONE)
    w.broken = { 'canvas::notes::send': { code: 'timeout', message: 'x' } }
    await host.press('send')
    await host.settle()
    expect(lastToast()).toBe('Couldn’t send the notes. No answer came in time. Try again')
    expect(has('send')).toBe(true)
  })
  it('and when nobody can tell, sending again sends them once', async () => {
    const w = await open(only(checkout('draft'), { lost: new Set(['canvas::notes::send']) }), PHONE)
    w.broken = { 'canvas::get': { code: 'connection_lost', message: 'x' } }
    await host.press('send')
    await host.settle()
    expect(lastToast()).toBe('Couldn’t send the notes. No answer came in time. Try again')
    w.broken = {}
    await host.press('send')
    await host.settle()
    expect(w.canvases[0].rounds).toHaveLength(4)
    expect(has('send')).toBe(false)
    const [first, second, ...others] = keys(host, 'canvas::notes::send')
    expect(first).toMatch(/^[a-z0-9-]{8,64}$/)
    expect(second).toBe(first)
    expect(others).toEqual([])
  })
  it('has the same key for the same note, and another for the next one', async () => {
    const w = await open(only(checkout('draft')), DESKTOP)
    w.broken = { 'canvas::notes::add': { code: 'timeout', message: 'x' } }
    await write('Larger')
    await host.press('add')
    await host.settle()
    await host.type('words', 'Larger still')
    await host.press('add')
    await host.settle()
    await host.type('words', 'Larger')
    w.broken = {}
    await host.press('add')
    await host.settle()
    await write('Larger')
    await host.press('add')
    await host.settle()
    const [one, other, again, next] = keys(host, 'canvas::notes::add')
    expect(again).toBe(one)
    expect(new Set([one, other, next]).size).toBe(3)
    expect(w.canvases[0].drafts.filter((n) => n.words === 'Larger')).toHaveLength(2)
  })
  it('of a canvas handed over is asked for again with its key', async () => {
    const w = only(checkout('draft'))
    host = await app(w, { env: PHONE })
    await host.mount('agent', { id: 'checkout' } as never)
    await host.tick(300)
    w.broken = { 'canvas::hand': { code: 'timeout', message: 'x' } }
    await host.press('hand')
    await host.settle()
    w.broken = {}
    await host.press('hand')
    await host.settle()
    const [first, second] = keys(host, 'canvas::hand')
    expect(second).toBe(first)
    expect(first).toBeTruthy()
    expect(has('handed')).toBe(true)
  })
  it('of a round brought back, which has no key, says to look first', async () => {
    const w = only(checkout('done'))
    host = await app(w, { env: PHONE })
    await host.mount('rounds', { id: 'checkout' } as never)
    await host.tick(300)
    const no = { code: 'connection_lost', message: 'x' }
    w.broken = { 'canvas::rounds::bring-back': no, 'canvas::get': no }
    await host.press('bring-2')
    await host.settle()
    expect(lastToast()).toBe('No answer came: look here again before you bring it back once more')
  })
  it('notes that went a moment ago from another device are only said to have gone', async () => {
    const w = await open(only(checkout('draft')), PHONE)
    const c = w.canvases[0]
    c.rounds.push({ ...checkout('waiting').rounds[3], created_at: host.clock })
    c.drafts = []
    await host.press('send')
    await host.settle()
    expect(lastToast()).toBe('Your notes were sent a moment ago')
    expect(has('send')).toBe(false)
  })
  it('is a canvas handed over all the same', async () => {
    host = await app(only(checkout('draft'), { lost: new Set(['canvas::hand']) }), { env: PHONE })
    await host.mount('agent', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('hand')
    await host.settle()
    expect(has('handed')).toBe(true)
    expect(host.toasts).toEqual([])
  })
  it('is a round that came back', async () => {
    const w = only(checkout('done'), { lost: new Set(['canvas::rounds::bring-back']) })
    host = await app(w, { env: PHONE })
    await host.mount('rounds', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('bring-2')
    await host.settle()
    expect(lastToast()).toBe('Slow stock is back, as round 5')
  })
})

describe('sizes', () => {
  const many = (n: number): Canvas[] =>
    Array.from({ length: n }, (_, i) => ({
      ...checkout('done'),
      id: `c${i}`,
      title: `Canvas ${i}`,
      project: `acme/p${i % 20}`,
    }))
  it('a library of 1,200 says how many are here, and opens a project with all of its canvases', async () => {
    const pick = { ui: { actionMenu: () => 0 } }
    host = await app(world({ canvases: many(1200) }), { env: PHONE, ...pick })
    await host.mount('root')
    await host.tick(2000)
    expect(subtitle()).toBe('The last 1,000 of 1,200 canvases')
    expect(said()).toContain('200 older canvases not shown here.')
    expect(said()).toContain('60 canvases')
    await host.press('projects')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'shelf', params: { project: 'acme/p0' } })
    await host.tick(500)
    expect(called(host, 'canvas::list').pop()).toMatchObject({ project: 'acme/p0' })
    expect(subtitle()).toBe('60 canvases')
  })
  it.each([
    ['desktop', DESKTOP, 'drafts'],
    ['phone', PHONE, 'drafts'],
    ['desktop', DESKTOP, 'sent'],
    ['phone', PHONE, 'sent'],
  ] as const)('500 notes on 300 screens are no long step, on a %s', async (_where, env, where) => {
    const c = large(300)
    const notes = Array.from({ length: 500 }, (_, i) => ({
      id: `d${i}`,
      n: i + 1,
      state: where === 'sent' ? 'waiting' : 'draft',
      board: c.scene[i % c.scene.length].id,
      x: 0.5,
      y: 0.5,
      words: `Note ${i}`,
    }))
    if (where === 'drafts') c.drafts = notes
    else c.rounds.push({ ...checkout('sent').rounds.slice(-1)[0], round: c.rounds.length + 1, notes })
    await open(only(c), env)
    await host.tick(1000)
    expect(pins().length).toBeLessThanOrEqual(500)
    // Of so many, only the pins of the screens in view.
    const on = c.scene[0]
    await host.region('surface', [on.x, on.y, on.w * 2, on.h, 1])
    expect(pins().length).toBeGreaterThan(0)
    expect(new Set(pins().map((p) => p.board)).size).toBeLessThanOrEqual(3)
    // A phone says how many are to be sent, and lists them on a page of their own.
    if (env === DESKTOP || where === 'sent') {
      expect(host.findAll({ type: 'Pin' })).toHaveLength(60)
      expect(said()).toContain('440 more notes')
      await host.press('more-notes')
      await host.tick(500)
      expect(host.findAll({ type: 'Pin' })).toHaveLength(120)
    }
    await changed(host, 'large', 'notes')
  })
})

describe('what is said of it', () => {
  it('a library that couldn’t be read again says so, with a way to try', async () => {
    const w = world({ canvases: [checkout('done')] })
    for (const env of [PHONE, DESKTOP]) {
      host = await app(w, { env })
      await host.mount('root')
      await host.tick(300)
      w.broken = { 'canvas::list': { code: 'timeout', message: 'no answer' } }
      await changed(host, 'checkout', 'canvas')
      await host.tick(500)
      expect(said()).toContain('This may be out of date. No answer came in time | Try again')
      w.broken = {}
      await host.press('refresh')
      await host.settle()
      expect(has('stale')).toBe(false)
      if (env === PHONE) host.dispose()
    }
  })
  it('and an engine that can’t write to its disk says so once, and that all can still be looked at', async () => {
    const w = world({ canvases: [checkout('done')], disk: 'No space left on device (os error 28)' })
    const text =
      'The engine can’t write to its disk. You can look at everything, but notes can’t be kept until there is room on it.'
    const once = () => expect(said().split(text)).toHaveLength(2)
    host = await app(w, { env: PHONE })
    await host.mount('root')
    await host.tick(300)
    once()
    host.dispose()
    await open(w)
    once()
    expect(said()).not.toContain('os error')
    host.dispose()
    host = await app(w, { env: PHONE })
    await host.mount('rounds', { id: 'checkout' } as never)
    await host.tick(300)
    once()
  })
  it('rounds that can’t be read are named, and the others are there', async () => {
    host = await app(only(checkout('done'), { brokenRounds: [1, 2] }), { env: PHONE })
    await host.mount('rounds', { id: 'checkout' } as never)
    await host.tick(300)
    expect(has('unreadable')).toBe(true)
    expect(host.prop('unreadable', 'headline')).toBe('Rounds 1 and 2 can’t be read')
    expect(said()).not.toContain('line 1 column 1')
    expect(has('compare')).toBe(true)
  })
  it('so do the rounds of a canvas', async () => {
    const w = only(checkout('done'))
    host = await app(w, { env: PHONE })
    await host.mount('rounds', { id: 'checkout' } as never)
    await host.tick(300)
    w.broken = { 'canvas::get': { code: 'connection_lost', message: 'x' } }
    await changed(host, 'checkout', 'round')
    await host.tick(500)
    expect(said()).toContain('This may be out of date.')
    w.broken = {}
    await host.press('refresh')
    await host.settle()
    expect(has('stale')).toBe(false)
  })
  it('an older search never answers for a newer one', async () => {
    const hold = new Held(['canvas::find'])
    const w = world()
    host = await app(w, { env: PHONE, hold })
    await host.mount('search')
    await host.type('find', 'coupon')
    await host.tick(300)
    await hold.let(host, 'canvas::find')
    const first = said()
    expect(has('found')).toBe(true)
    await host.type('find', 'delivery')
    await host.tick(300)
    // What was found stays a moment, so that nothing blinks, and no longer.
    expect(said()).toBe(first)
    await host.tick(1_000)
    expect(has('found')).toBe(false)
    await hold.let(host, 'canvas::find')
    expect(has('found') || has('none')).toBe(true)
    w.broken = { 'canvas::find': { code: 'timeout', message: 'x' } }
    await host.type('find', 'coupon')
    await host.tick(300)
    expect(has('found') || has('none')).toBe(false)
    expect(said()).toContain('No answer came in time. Try again')
  })
  it('a chat that doesn’t open is said', async () => {
    host = await app(world({ canvases: [] }), { env: PHONE, ui: { chat: () => false } })
    await host.mount('root')
    await host.tick(300)
    await host.press('ask')
    await host.settle()
    expect(lastToast()).toBe('The chat didn’t open. Open the Chat yourself, and ask an agent there for a canvas')
  })
  it('a wait of more than five seconds says what it is for', async () => {
    const hold = new Held(['canvas::hand'])
    host = await app(only(checkout('draft')), { env: PHONE, hold })
    await host.mount('agent', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('hand')
    await host.tick(4_000)
    expect(has('slow')).toBe(false)
    await host.tick(1_500)
    expect(said()).toContain('It can take a minute.')
    await hold.let(host, 'canvas::hand')
    expect(has('slow')).toBe(false)
  })
  it('a first reading that takes long says that it goes on', async () => {
    const hold = new Held(['canvas::get'])
    host = await app(only(checkout('draft')), { env: PHONE, hold })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(5_500)
    expect(has('late')).toBe(true)
    await hold.let(host, 'canvas::get')
    expect(has('late')).toBe(false)
  })
  it('nothing of the worker’s own words is shown', async () => {
    const w = await open(only(checkout('draft')), PHONE)
    w.broken = { 'canvas::notes::send': { code: 'internal', message: 'panicked at src/x.rs:12' } }
    await host.press('send')
    await host.settle()
    expect(lastToast()).toBe('Couldn’t send the notes. Something went wrong on the engine. Try again in a moment')
  })
  it('a name of 5,000 letters with a line break breaks nothing', async () => {
    const title = `\u202E${'Ж'.repeat(2500)}${'a'.repeat(2500)}\nsecond line`
    await open(only({ ...checkout('draft'), title }), PHONE)
    expect(words(host).some((s) => s.includes('second line'))).toBe(true)
  })
})

describe('the small map', () => {
  const region = async (x: number, y: number, w: number, h: number, zoom: number) => {
    await host.region('surface', [x, y, w, h, zoom])
    return host.prop('surface', 'map') ?? true
  }
  it('leaves when it would lie on the screen that is picked, or on the only one in view', async () => {
    const w = await open(only(checkout('calm')), PHONE)
    const pay = w.canvases[0].scene.find((b) => b.id === 'pay')
    if (!pay) throw new Error('no pay')
    // The screen fills the view.
    expect(await region(pay.x, pay.y, 390, 600, 1)).toBe(false)
    // Several, seen from afar, and none is picked.
    expect(await region(pay.x - 1500, pay.y - 300, 3000, 4000, 0.13)).toBe(true)
    await host.press('surface', 'pay')
    expect(await region(pay.x - 1500, pay.y - 300, 3000, 4000, 0.13)).toBe(true)
    expect(await region(pay.x - 2350, pay.y - 3000, 3000, 4000, 0.13)).toBe(false)
  })
})
