/** An open canvas: its surface, the notes on it, the round they make, and what came of it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP, FOLD, Held, PHONE, words } from './fake'
import { begins, checkout, ends, large, NOW, only, type Stage, type World, world } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

type Pinned = { id: string; board: string; state?: string; n?: number; active?: boolean }
const pins = () => host.prop('surface', 'pins') as Pinned[]
const boards = () => host.prop('surface', 'boards') as { id: string; state?: string; files?: { key: string }[] }[]
const board = (id: string) => boards().find((b) => b.id === id)
const text = (tag: string) => host.prop(tag, 'text')
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const lastToast = () => host.toasts[host.toasts.length - 1]?.text

async function canvas(
  w: World,
  env: object = PHONE,
  options: Parameters<typeof app>[1] = {},
  params: object = {},
): Promise<World> {
  host = await app(w, { env, ...options })
  await host.mount('canvas', { id: 'checkout', ...params } as never)
  await host.tick(300)
  return w
}
const at = (stage: Stage, env: object = PHONE, options: Parameters<typeof app>[1] = {}) =>
  canvas(only(checkout(stage)), env, options)
const theOne = (w: World) => w.canvases[0]

describe('a canvas that can’t be shown', () => {
  it('says that it is gone, with the way to the others', async () => {
    await canvas(world({ canvases: [] }))
    expect(words(host)).toContain('This canvas is gone')
  })
  it('says so when it is deleted while it is open', async () => {
    const w = await at('draft')
    w.canvases = []
    await changed(host, 'checkout', 'canvas')
    expect(words(host)).toContain('This canvas is gone')
  })
  it('says why it can’t be read, and reads again', async () => {
    const w = only(checkout('draft'), { broken: { 'canvas::get': { code: 'timeout', message: 'x' } } })
    await canvas(w)
    expect(words(host)).toContain('Couldn’t read this canvas')
    w.broken = {}
    await host.press('retry')
    expect(text('panel-title')).toBe('All screens')
  })
  it('keeps what it shows when a later read fails, and says that it may be old', async () => {
    const w = await at('draft')
    w.broken = { 'canvas::get': { code: 'timeout', message: 'x' } }
    await changed(host, 'checkout')
    expect(boards()).toHaveLength(8)
    expect(text('stale')).toMatch(/^This may be out of date/)
  })
  it('says what comes when no screen is planned yet', async () => {
    const w = only({ ...checkout('calm'), scene: [], rounds: [] })
    await canvas(w)
    expect(words(host)).toContain('No screens yet')
    expect(has('surface')).toBe(false)
    await host.press('add-note').catch(() => undefined)
  })
})

describe('the surface', () => {
  it('has the screens, their sections, and the notes that weren’t sent', async () => {
    await at('draft')
    expect(boards().map((b) => b.id)).toEqual(['cart', 'addr', 'pay', 'done', 'late', 'kept', 'fold', 'wide'])
    expect(pins().map((p) => [p.board, p.n, p.state])).toEqual([
      ['addr', 1, 'draft'],
      ['pay', 2, 'draft'],
    ])
    expect((host.prop('surface', 'labels') as { text: string }[]).map((l) => l.text)).toEqual([
      'The way through',
      'When the warehouse is slow',
      'Bigger screens',
    ])
  })
  it('is seen whole on a computer, and at the notes on a phone', async () => {
    await at('draft', DESKTOP)
    expect(host.prop('surface', 'view')).toMatchObject({ all: true })
    host.dispose()
    await at('draft')
    const view = host.prop('surface', 'view') as { x: number; w: number }
    expect(view.x + view.w / 2).toBe(960)
  })
  it('says a screen’s size on a phone, and what is wrong when it couldn’t be drawn', async () => {
    const w = only(checkout('calm'))
    theOne(w).scene = theOne(w).scene.map((b) =>
      b.id === 'cart' ? { ...b, trouble: 'This page took too long to draw' } : b,
    )
    await canvas(w)
    await host.press('surface', 'pay')
    expect(text('panel-title')).toBe('Payment')
    expect(words(host)).toContain('390 × 844')
    await host.press('surface', 'cart')
    expect(words(host)).toContain('It can’t be shown. Write a note on it, and the agent sees to it')
    expect(words(host)).not.toContain('This page took too long to draw')
    expect(board('cart')?.files ?? []).toEqual([])
  })
  it('takes 120 screens', async () => {
    host = await app(only(large()), { env: DESKTOP })
    await host.mount('canvas', { id: 'large' })
    await host.tick(300)
    expect(boards()).toHaveLength(120)
  })
  it('finds words in its screens, and goes from one to the next', async () => {
    await at('calm', DESKTOP)
    await host.type('find', 'enamel')
    await host.tick(300)
    expect(text('found')).toBe('2 of 8')
    expect(
      boards()
        .filter((b) => b.state !== 'planned')
        .map((b) => b.id),
    ).toEqual(['cart', 'wide'])
    await host.submit('find')
    await host.submit('find')
    expect(host.prop('surface', 'selected')).toBe('wide')
    await host.type('find', '')
    expect(boards().every((b) => b.state !== 'planned')).toBe(true)
  })
  it('doesn’t change when what is read again is the same', async () => {
    await at('draft', DESKTOP)
    const view = host.prop('surface', 'view')
    await changed(host, 'checkout', 'canvas')
    expect(host.prop('surface', 'view')).toEqual(view)
  })
})

describe('a screen that goes out', () => {
  it('is copied as a picture, as a page, or shared', async () => {
    await at('draft')
    await host.press('surface', 'pay')
    await host.press('copy-it')
    expect(host.prop('copy', 'open')).toBe(true)
    await host.press('copy-png')
    expect(called(host, 'canvas::export')).toEqual([{ canvas_id: 'checkout', as: 'png', boards: ['pay'] }])
    expect(host.clipboardFiles[0]).toMatchObject({ as: 'image', mime: 'image/png' })
    expect(lastToast()).toBe('Copied Payment as PNG')
    await host.press('copy-it')
    await host.press('copy-html')
    expect(host.clipboardFiles[1]).toMatchObject({ as: 'text', mime: 'text/html' })
    await host.press('copy-it')
    await host.press('share')
    expect(host.shared).toHaveLength(1)
  })
  it('asks which one when none is picked', async () => {
    await at('draft')
    await host.press('copy-it')
    expect(lastToast()).toBe('Tap the screen you want first')
    expect(called(host, 'canvas::export')).toEqual([])
  })
  it('has the keys of a keyboard on a computer', async () => {
    await at('draft', DESKTOP)
    await host.press('surface', 'pay')
    await host.shortcut('c')
    await host.shortcut('shift+c')
    expect(called(host, 'canvas::export').map((p) => p.as)).toEqual(['png', 'html'])
  })
  it('never says that it was shared, which nobody knows', async () => {
    await at('draft')
    await host.press('surface', 'pay')
    await host.press('copy-it')
    await host.press('share')
    expect(host.shared).toHaveLength(1)
    expect(host.toasts).toEqual([])
  })
  it('says nothing when the person left before it went', async () => {
    await at('draft', PHONE, { calls: { 'canvas::file': () => new Promise(() => {}) } as never })
    await host.press('surface', 'pay')
    await host.press('copy-it')
    await host.press('share')
    await host.press('agent')
    expect(host.pending.size).toBe(1)
    expect(host.toasts).toEqual([])
  })
  it('waits for another press when it took longer to make than a touch lasts', async () => {
    const hold = new Held(['canvas::export'])
    let asked = 0
    await at('draft', PHONE, {
      hold,
      ui: {
        actionMenu: (args) =>
          (args as { actions: { label: string }[] }).actions.findIndex((a) => a.label === 'Save all the screens'),
        toast: () => ++asked > 1,
      },
    })
    await host.press('more')
    await host.tick(61_000)
    await hold.let(host, 'canvas::export')
    expect(host.toasts.slice(-1)[0]).toMatchObject({ text: 'checkout.zip is ready', action: 'Save it' })
    expect(host.saved).toEqual([])
    // It isn't made again: the one that waits goes.
    await host.press('more')
    await host.settle()
    expect(host.saved).toHaveLength(1)
    expect(called(host, 'canvas::export')).toHaveLength(1)
  })
  it('says why it couldn’t be copied', async () => {
    await canvas(only(checkout('draft'), { broken: { 'canvas::export': { code: 'timeout', message: 'x' } } }), DESKTOP)
    await host.press('surface', 'pay')
    await host.press('bar-png')
    expect(lastToast()).toMatch(/^Couldn’t copy Payment. No answer/)
    expect(host.clipboardFiles).toEqual([])
  })
})

describe('the bar of the screen that is picked', () => {
  for (const [where, env] of [
    ['a fold', FOLD],
    ['a computer', DESKTOP],
  ] as const)
    it(`goes while one writes, and is there again after it, on ${where}`, async () => {
      await at('calm', env)
      await host.press('surface', 'pay', 0.5, 0.5)
      expect(has('bar-note')).toBe(true)
      await host.press('bar-note')
      await host.press('surface', 'pay', 0.5, 0.9)
      expect([has('words'), has('bar-play'), has('bar-note')]).toEqual([true, false, false])
      // The way to stop a page stays, whatever is written.
      await host.emit('surface', 'play', ['pay'])
      expect([has('words'), has('bar-stop')]).toEqual([true, true])
      await host.press('bar-stop')
      expect(has('bar-stop')).toBe(false)
      await host.press('cancel')
      expect([host.prop('surface', 'selected'), has('bar-note')]).toEqual(['pay', true])
    })
})

describe('one screen held, or clicked with the right button', () => {
  const held = async (stage: Stage, of: string, pick: string, env: object = PHONE) => {
    let labels: string[] = []
    await at(stage, env, {
      ui: {
        actionMenu: (args) => {
          labels = (args as { actions: { label: string }[] }).actions.map((a) => a.label)
          return labels.indexOf(pick)
        },
      },
    })
    await host.longPress('surface', of)
    await host.settle()
    return labels
  }
  it('has everything that can be done with it', async () => {
    expect(await held('calm', 'pay', '')).toEqual([
      'Play',
      'Write a note',
      'Copy as PNG',
      'Copy as HTML',
      'Share the picture',
      'Keep it on Home',
    ])
    expect(host.prop('surface', 'selected')).toBe('pay')
  })
  it('can’t be played nor copied while it is drawn, and takes a note', async () => {
    expect(await held('born', 'addr', '')).toEqual(['Write a note', 'Keep it on Home'])
  })
  it('takes a note about all of it, with no spot', async () => {
    await held('calm', 'pay', 'Write a note', DESKTOP)
    await host.type('words', 'Fewer words')
    await host.press('add')
    expect(called(host, 'canvas::notes::add')).toEqual([{ canvas_id: 'checkout', words: 'Fewer words', board: 'pay' }])
  })
  it('is copied from there', async () => {
    await held('calm', 'cart', 'Copy as PNG')
    expect(called(host, 'canvas::export')).toEqual([{ canvas_id: 'checkout', as: 'png', boards: ['cart'] }])
  })
})

describe('Escape', () => {
  it('stops the page that plays', async () => {
    await at('calm', DESKTOP)
    await host.press('surface', 'pay')
    await host.press('bar-play')
    await host.escape('surface')
    expect(host.prop('surface', 'playing')).toBeFalsy()
  })
  it('stops pointing, and keeps the words that are written', async () => {
    await at('calm', DESKTOP)
    await host.shortcut('n')
    expect(host.prop('surface', 'mode')).toBe('point')
    await host.escape('surface')
    expect(host.prop('surface', 'mode')).toBe('browse')
    await host.shortcut('n')
    await host.press('surface', 'pay', 0.5, 0.5)
    await host.type('words', 'Fewer words')
    await host.escape('surface')
    expect(host.prop('surface', 'mode')).toBe('browse')
    expect(host.prop('words', 'value')).toBe('Fewer words')
  })
})

describe('writing a note', () => {
  const write = async (said: string, x = 0.72, y = 0.52) => {
    await host.press('note')
    await host.press('surface', 'pay', x, y)
    await host.type('words', said)
  }
  it('is a tap on the spot, the words, and one more line', async () => {
    await at('draft')
    await write('The coupon can be smaller.')
    // It is on the screen while it is written.
    expect(pins().map((p) => [p.n, p.active ?? false])).toEqual([
      [1, false],
      [2, false],
      [3, true],
    ])
    await host.press('add')
    expect(called(host, 'canvas::notes::add')).toEqual([
      { canvas_id: 'checkout', words: 'The coupon can be smaller.', board: 'pay', x: 0.72, y: 0.52 },
    ])
    await host.settle()
    // Still pointing: the next one is a tap away.
    expect(has('aiming')).toBe(true)
    expect(text('send')).toBe('Send 3 notes')
  })
  it('can be about all of it', async () => {
    await at('draft')
    await host.press('note')
    await host.press('whole')
    await host.type('words', 'More air everywhere')
    await host.press('add')
    expect(called(host, 'canvas::notes::add')).toEqual([{ canvas_id: 'checkout', words: 'More air everywhere' }])
  })
  it('goes to where the person taps next while nothing is said in it', async () => {
    await at('draft')
    await write('')
    await host.press('surface', 'addr', 0.1, 0.2)
    await host.type('words', 'Smaller')
    await host.press('add')
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ board: 'addr', x: 0.1, y: 0.2, words: 'Smaller' })
    expect(has('waits')).toBe(false)
  })
  it('keeps the words when they couldn’t be kept by the worker', async () => {
    const w = await at('draft')
    w.broken = { 'canvas::notes::add': { code: 'timeout', message: 'x' } }
    await write('The coupon can be smaller.')
    await host.press('add')
    expect(lastToast()).toMatch(/^Couldn’t keep the note/)
    expect(host.prop('words', 'value')).toBe('The coupon can be smaller.')
    w.broken = {}
    await host.press('add')
    await host.settle()
    expect(theOne(w).drafts).toHaveLength(3)
  })
  it('is one note when its answer was lost on the way', async () => {
    const w = only(checkout('draft'), { lost: new Set(['canvas::notes::add']) })
    await canvas(w)
    await write('The coupon can be smaller.')
    await host.press('add')
    await host.settle()
    expect(theOne(w).drafts).toHaveLength(3)
    expect(has('writing')).toBe(false)
    expect(text('send')).toBe('Send 3 notes')
  })
  it('is on the device while it is written: it is there when the canvas is opened again', async () => {
    const w = await at('draft')
    await write('Half a sente')
    await host.tick(500)
    const storage = Object.fromEntries(host.storage) as never
    host.dispose()
    await canvas(w, PHONE, { storage })
    expect(host.prop('words', 'value')).toBe('Half a sente')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Half a sente', board: 'pay' })
    await host.tick(500)
    expect(host.storage.has('note checkout')).toBe(false)
  })
  it('is kept too when the person leaves in the middle of a word', async () => {
    await at('draft')
    await write('Ha')
    await host.unmount((host.deck[host.deck.length - 1] as { inst: number } | undefined)?.inst ?? 1)
    await host.settle()
    expect(host.storage.get('note checkout')).toMatchObject({ now: { words: 'Ha', board: 'pay' } })
  })
  it('stays while the canvas changes under it', async () => {
    const w = await at('draft')
    await write('The coupon can be')
    theOne(w).title = 'Checkout, shorter'
    await changed(host, 'checkout')
    expect(host.prop('words', 'value')).toBe('The coupon can be')
    expect(words(host)).toContain('Checkout, shorter')
  })
  it('can’t be added empty, nor with no engine', async () => {
    await at('draft')
    await write('   ')
    expect(host.prop('add', 'enabled')).toBe(false)
    await host.type('words', 'Smaller')
    expect(host.prop('add', 'enabled')).toBe(true)
    await host.env({ online: false })
    expect(host.prop('add', 'enabled')).toBe(false)
  })
  it('begins with a few words for who would rather tap', async () => {
    await at('draft')
    await write('')
    await host.press('begin-Make it bigger')
    expect(host.prop('words', 'value')).toBe('Make it bigger')
  })
  it('is changed by a tap on it, and taken off with a way back', async () => {
    const w = only(checkout('draft'))
    await canvas(w, DESKTOP, { ui: { toast: () => true } })
    await host.open('surface', 'n1')
    expect(host.prop('words', 'value')).toBe('Ask only the postcode. The street comes from it.')
    await host.type('words', 'Ask only the postcode')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::edit')).toEqual([
      { canvas_id: 'checkout', note: 'n1', words: 'Ask only the postcode' },
    ])
    await host.press('remove-n2')
    await host.settle()
    expect(theOne(w).drafts.map((n) => n.words)).toEqual([
      'Ask only the postcode',
      'Show the Pix price here, not at the end.',
    ])
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ board: 'pay', x: 0.3, y: 0.36 })
  })
  it('starts and stops with one key', async () => {
    await at('draft', DESKTOP)
    await host.shortcut('n')
    await host.press('surface', 'pay')
    expect(has('writing')).toBe(true)
    await host.shortcut('n')
    expect([has('writing'), has('aiming')]).toEqual([false, false])
  })
})

describe('sending them', () => {
  it('sends all of them as one round, and says who has them', async () => {
    const w = await at('draft')
    await host.press('send')
    await host.settle()
    expect(called(host, 'canvas::notes::send')).toEqual([{ canvas_id: 'checkout' }])
    expect(text('panel-title')).toBe('Your notes are with Checkout redesign')
    begins(w, 'checkout')
    await changed(host, 'checkout')
    expect(text('panel-title')).toBe('Checkout redesign is drawing')
    expect(words(host)).toContain('0 of 2')
    expect(pins().map((p) => p.state)).toEqual(['doing', 'waiting'])
  })
  it('sends them once, however fast it is tapped', async () => {
    const hold = new Held(['canvas::notes::send'])
    await at('draft', PHONE, { hold })
    await host.press('send')
    await host.emit('send', 'press')
    await hold.let(host, 'canvas::notes::send')
    expect(called(host, 'canvas::notes::send')).toHaveLength(1)
  })
  it('keeps them when they couldn’t be sent', async () => {
    await canvas(only(checkout('draft'), { broken: { 'canvas::notes::send': { code: 'timeout', message: 'x' } } }))
    await host.press('send')
    await host.settle()
    expect(lastToast()).toMatch(/^Couldn’t send the notes/)
    expect(text('drafts')).toBe('2 notes, not sent')
  })
  it('says it when nobody hears them', async () => {
    await canvas(only(checkout('draft'), { deaf: 'its conversation was deleted' }))
    await host.press('send')
    await host.settle()
    expect(lastToast()).toBe('Sent, but no chat hears them. Hand the canvas to another chat')
  })
  it('tells the agent again of a round nobody reads', async () => {
    const w = only(checkout('waiting'))
    theOne(w).rounds[3].stuck = true
    await canvas(w)
    await host.press('tell-again')
    expect(called(host, 'canvas::notes::send')).toEqual([{ canvas_id: 'checkout', round: 4 }])
    expect(lastToast()).toBe('Told Checkout redesign again')
  })
  it('says since when the agent is busy with something else: then telling it again is no use', async () => {
    const w = only(checkout('waiting'))
    Object.assign(theOne(w).rounds[3], { stuck: true, busySince: NOW - 40 * 60_000 })
    await canvas(w)
    expect(host.prop('stuck', 'detail')).toBe(
      'Checkout redesign has been busy with something else since 13:52. It reads your notes when that ends.',
    )
    expect(words(host)).not.toContain('Tell it again')
    await host.press('tell-again')
    expect(host.chats).toEqual([{ session: theOne(w).agent?.session_id }])
  })
  it('has the way to choose an agent when the canvas has none', async () => {
    const w = only(checkout('waiting'))
    theOne(w).agent = undefined
    await canvas(w)
    expect(words(host)).toContain('Nobody hears your notes')
    await host.press('tell-again')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'agent', params: { id: 'checkout' } })
  })
  it('takes notes while a round is drawn: they are the next one', async () => {
    const w = await at('sent')
    await host.press('add-note')
    await host.press('surface', 'cart')
    await host.type('words', 'The total first')
    await host.press('add')
    await host.press('send')
    await host.settle()
    expect(theOne(w).rounds[4]).toMatchObject({ round: 5, status: 'sent' })
    expect(lastToast()).toBe('1 note sent. Checkout redesign reads them when this round is done')
  })
})

describe('while it is drawn', () => {
  it('shows the screen being drawn, with the agent on it, and how far it is', async () => {
    await at('sent', DESKTOP)
    expect(board('pay')?.state).toBe('drawing')
    expect(host.prop('surface', 'cursor')).toMatchObject({ board: 'pay', label: 'Checkout redesign' })
    expect(text('panel-title')).toBe('Drawing round 4')
    expect(text('panel-line')).toBe('1 of 3 notes are done. You can close this: the work goes on.')
  })
  it('goes to what changed when it is done', async () => {
    const w = await at('sent')
    ends(w, 'checkout', { addr: 'co-addr', pay: 'co-pay' })
    await changed(host, 'checkout', 'round')
    expect(text('panel-title')).toBe('2 screens changed')
    expect(host.prop('surface', 'view')).toMatchObject({ boards: ['addr'] })
    expect(pins().map((p) => p.state)).toEqual(['done', 'done', 'done'])
  })
  it('doesn’t take a person who writes away from their words', async () => {
    const w = await at('sent')
    await host.press('add-note')
    await host.press('surface', 'cart')
    await host.type('words', 'The total')
    ends(w, 'checkout', { addr: 'co-addr', pay: 'co-pay' })
    await changed(host, 'checkout', 'round')
    expect(host.prop('words', 'value')).toBe('The total')
  })
  it('nor from a note they are changing', async () => {
    const w = only(checkout('sent'))
    theOne(w).drafts = checkout('draft')
      .drafts.slice(0, 1)
      .map((n) => ({ ...n, id: 'd1' }))
    await canvas(w, DESKTOP)
    await host.open('surface', 'd1')
    expect(has('writing')).toBe(true)
    const view = host.prop('surface', 'view')
    ends(w, 'checkout', { addr: 'co-addr', pay: 'co-pay' })
    await changed(host, 'checkout', 'round')
    expect(host.prop('surface', 'view')).toEqual(view)
    expect(has('writing')).toBe(true)
  })
})

describe('what came of it', () => {
  it('says each answer in turn, then that all of them were seen', async () => {
    const w = await at('done')
    expect(text('panel-title')).toBe('2 screens changed')
    expect(text('answer-n1')).toBe('The street comes from the postcode now. Seven fields became three.')
    expect(text('next')).toBe('Next, 2 of 3')
    expect(text('which-round')).toBe('Round 4 · 1 of 3')
    await host.press('next')
    expect(host.prop('surface', 'view')).toMatchObject({ boards: ['pay'] })
    await host.press('next')
    expect(has('next')).toBe(false)
    await host.press('good')
    expect(called(host, 'canvas::update')).toEqual([{ canvas_id: 'checkout', seen_round: 4 }])
    expect(text('panel-title')).toBe('All screens')
    expect(theOne(w).seen).toBe(4)
  })
  it('shows it as it was for as long as the button is held', async () => {
    await at('done', DESKTOP)
    expect(board('addr')?.files?.[0].key).toContain('co-addr-')
    await host.hold('hold', 'start')
    expect(board('addr')?.files?.[0].key).toContain('co-addr1-')
    expect(board('cart')?.files?.[0].key).toContain('co-cart-')
    expect(pins()).toEqual([])
    expect(text('hold')).toBe('As after Bigger screens')
    await host.hold('hold', 'release')
    expect(board('addr')?.files?.[0].key).toContain('co-addr-')
  })
  it('opens the two side by side', async () => {
    await at('done', DESKTOP)
    await host.press('compare')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'round', params: { round: 4 } })
  })
  it('answers what the agent asked, where it asked it', async () => {
    const w = only(checkout('done'))
    const note = theOne(w).rounds[3].notes[1]
    Object.assign(note, { state: 'asked', answer: undefined, question: 'With the discount, or without it?' })
    await canvas(w, DESKTOP)
    expect(text('question-n2')).toBe('With the discount, or without it?')
    expect(has('answer-n2')).toBe(false)
    await host.press('reply-n2')
    expect(words(host)).toContain('With the discount, or without it?')
    await host.type('words', 'With it')
    await host.press('add')
    expect(called(host, 'canvas::notes::add')).toEqual([
      { canvas_id: 'checkout', words: 'With it', board: 'pay', x: 0.3, y: 0.36, reply_to: 'n2' },
    ])
  })
  for (const [where, env] of [
    ['a computer', DESKTOP],
    ['a phone', PHONE],
  ] as const)
    it(`shows what it did and then what it asks, when it says both, on ${where}`, async () => {
      const w = only(checkout('done'))
      const note = theOne(w).rounds[3].notes[0]
      Object.assign(note, { state: 'asked', answer: 'It is one page now.', question: 'And the old link?' })
      await canvas(w, env)
      expect(text(`answer-${note.id}`)).toBe('It is one page now.')
      const said = words(host)
      expect(said.indexOf('It is one page now.')).toBeLessThan(said.indexOf('And the old link?'))
      await host.press(`reply-${note.id}`)
      await host.type('words', 'It goes to the new page')
      await host.press('add')
      expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ reply_to: note.id })
    })
  it('has nothing left to answer once it is answered, and keeps what was said', async () => {
    const w = only(checkout('done'))
    const note = theOne(w).rounds[3].notes[0]
    Object.assign(note, { state: 'done', answer: 'It is one page now.', question: 'And the old link?' })
    await canvas(w, DESKTOP)
    expect(words(host)).toContain('And the old link?')
    expect(has(`reply-${note.id}`)).toBe(false)
  })
  it('says what the agent said of a round that had no notes', async () => {
    const w = only(checkout('done'))
    Object.assign(theOne(w).rounds[3], {
      kind: 'asked',
      title: 'Shorter',
      notes: [],
      about: 'Make it shorter',
      summary: 'Two screens are one.',
    })
    await canvas(w)
    expect(words(host)).toContain('Two screens are one.')
    expect(has('good')).toBe(true)
  })
})

describe('as it was', () => {
  it('shows the screens after an earlier round, and those that weren’t there yet as outlines', async () => {
    await at('calm', DESKTOP)
    await host.press('round-1')
    await host.settle()
    expect(text('panel-title')).toBe('As it was after round 1')
    expect(
      boards()
        .filter((b) => b.state === 'planned')
        .map((b) => b.id),
    ).toEqual(['late', 'kept', 'fold', 'wide'])
    await host.press('now')
    expect(boards().some((b) => b.state === 'planned')).toBe(false)
  })
  it('is brought back as a new round, with a way to undo it', async () => {
    const w = only(checkout('calm'))
    let undo = false
    await canvas(w, DESKTOP, { ui: { toast: () => undo } })
    undo = true
    await host.press('round-2')
    await host.settle()
    await host.press('bring-back')
    await host.settle()
    expect(called(host, 'canvas::rounds::bring-back')).toEqual([
      { canvas_id: 'checkout', round: 2 },
      { canvas_id: 'checkout', round: 3 },
    ])
    expect(host.toasts.map((t) => t.text)).toContain('Slow stock is back, as round 4. Nothing was lost')
    expect(theOne(w).scene).toHaveLength(8)
  })
  it('waits for the round being drawn', async () => {
    await at('sent', DESKTOP)
    await host.press('round-1')
    await host.settle()
    expect(host.prop('bring-back', 'enabled')).toBe(false)
  })
  it('never shows one round under the name of another', async () => {
    const hold = new Held([])
    await at('calm', DESKTOP, { hold })
    await host.press('round-1')
    await host.settle()
    hold.fns.push('canvas::get')
    await host.press('round-2')
    expect(text('panel-title')).toBe('As it was after round 2')
    // Until its screens are here none is shown as if it were one of them.
    expect(host.prop('bring-back', 'enabled')).toBe(false)
    await hold.let(host, 'canvas::get')
    expect(host.prop('bring-back', 'enabled')).toBe(true)
    expect(
      boards()
        .filter((b) => b.state === 'planned')
        .map((b) => b.id),
    ).toEqual(['fold', 'wide'])
  })
  it('says why it can’t be shown', async () => {
    const w = await at('calm', DESKTOP)
    w.broken = { 'canvas::get': { code: 'timeout', message: 'x' } }
    await host.press('round-1')
    await host.settle()
    expect(has('past-error')).toBe(true)
    expect(host.prop('bring-back', 'enabled')).toBe(false)
  })
})

describe('the window', () => {
  it('goes from a phone to a fold and back with the note being written', async () => {
    await at('draft')
    await host.press('note')
    await host.press('surface', 'pay')
    await host.type('words', 'Smaller')
    await host.env(FOLD)
    expect(host.prop('words', 'value')).toBe('Smaller')
    expect(has('strip')).toBe(true)
    await host.env(PHONE)
    expect(host.prop('words', 'value')).toBe('Smaller')
    expect(has('strip')).toBe(false)
  })
  it('has the way to its agent', async () => {
    await at('draft')
    await host.press('agent')
    expect(host.deck[host.deck.length - 1]).toMatchObject({ name: 'agent', params: { id: 'checkout' } })
  })
})

it('reads the canvas once for several changes that come together', async () => {
  await at('sent')
  const before = called(host, 'canvas::get').length
  for (let i = 0; i < 5; i++) await host.emitObserved('canvas::on-change', { canvas_id: 'checkout', what: 'boards' })
  await host.tick(300)
  expect(called(host, 'canvas::get')).toHaveLength(before + 1)
  await changed(host, 'another')
  expect(called(host, 'canvas::get')).toHaveLength(before + 1)
  expect(NOW).toBeGreaterThan(0)
})
