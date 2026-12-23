/** A screen as it will be used: on a phone, at any width, and above the fold of a phone on a table. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, changed, DESKTOP, FOLD, PHONE, words } from './fake'
import { type Canvas, checkout, only, type Stage, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})

const text = (tag: string) => host.prop(tag, 'text')
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const lastToast = () => host.toasts[host.toasts.length - 1]?.text
const node = () => host.find('page').id
const src = () => (host.prop('page', 'src') as { key: string }).key
const page = () => (host.prop('page', 'page') ?? null) as { w: number; h?: number; radius?: number } | null
const top = () => host.deck[host.deck.length - 1] as unknown as { name: string; params: unknown }

const TABLE = {
  windowClass: 'wide',
  width: 882,
  height: 851,
  posture: 'tabletop',
  hinge: { at: 414, size: 24 },
} as const

async function play(w: World, board: string, env: object = PHONE, options: object = {}): Promise<World> {
  host = await app(w, { env, ...options })
  await host.mount('play', { id: 'checkout', board } as never)
  await host.tick(300)
  return w
}
const at = (stage: Stage, board: string, env: object = PHONE) => play(only(checkout(stage)), board, env)
/** The screens of the demo, one of them at another size. */
const sized = (id: string, w: number, h: number): Canvas => {
  const c = checkout('calm')
  return { ...c, scene: c.scene.map((b) => (b.id === id ? { ...b, w, h } : b)) }
}

describe('on a phone', () => {
  it('fills it, with four buttons over the page', async () => {
    await at('calm', 'pay')
    expect(page()).toBeNull()
    expect(host.find({ type: 'Page' }).props?.topBar).toBe(false)
    expect(['stop', 'replay', 'write', 'hide'].every(has)).toBe(true)
    expect(has('widths')).toBe(false)
  })
  it('has the whole window, without the app’s own bars', async () => {
    await at('calm', 'pay')
    expect(host.ready.pages.filter((p) => p.fullScreen).map((p) => p.name)).toEqual(['play'])
  })
  it('hides them, and brings them back', async () => {
    await at('calm', 'pay')
    await host.press('hide')
    expect(has('pill')).toBe(false)
    await host.press('show')
    expect(has('pill')).toBe(true)
  })
  it('shows all the width of a screen that isn’t a phone’s', async () => {
    await at('calm', 'wide')
    expect(page()).toEqual({ w: 1440 })
  })
  it('goes where the page’s links go, and begins again where it began', async () => {
    await at('calm', 'cart')
    const first = src()
    await host.link('page', 'address.html')
    expect(src()).not.toBe(first)
    const before = node()
    await host.press('replay')
    expect(src()).toBe(first)
    expect(node()).not.toBe(before)
  })
  it('begins the same page again', async () => {
    await at('calm', 'pay')
    const before = node()
    await host.press('replay')
    expect(node()).not.toBe(before)
  })
  it('says so when a link goes nowhere, or to what can’t be used', async () => {
    const c = checkout('calm')
    const w = only({
      ...c,
      scene: c.scene.map((b) =>
        b.id === 'cart' ? { ...b, links: [...(b.links ?? []), { href: 'late.html', board: 'late' }] } : b,
      ),
    })
    await play(w, 'cart')
    const first = src()
    await host.link('page', 'https://example.com')
    expect(lastToast()).toBe('That goes to no screen of this canvas')
    await host.link('page', 'late.html')
    expect(lastToast()).toBe('Stock is slow is only a picture')
    expect(src()).toBe(first)
  })
})

describe('a note from what plays', () => {
  it('goes back to the canvas under it, ready to point', async () => {
    host = await app(only(checkout('calm')), { env: PHONE })
    await host.mount('canvas', { id: 'checkout', board: 'cart' } as never)
    await host.tick(300)
    await host.press('play')
    expect(top()).toMatchObject({ name: 'play', params: { board: 'cart' } })
    await host.link('page', 'address.html')
    await host.press('write')
    await host.tick(300)
    expect(host.deck).toHaveLength(1)
    expect(host.prop('surface', 'mode')).toBe('point')
    expect(host.prop('surface', 'selected')).toBe('addr')
  })
  it('opens the canvas when it isn’t under it', async () => {
    await at('calm', 'pay', DESKTOP)
    await host.press('write')
    expect(top()).toMatchObject({ name: 'canvas', params: { id: 'checkout', board: 'pay', note: true } })
  })
  it('leaves the surface as it was when nothing was said', async () => {
    host = await app(only(checkout('calm')), { env: DESKTOP })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('play')
    await host.back()
    await host.tick(300)
    expect(host.prop('surface', 'mode')).not.toBe('point')
  })
})

describe('at any width', () => {
  it('begins as the screen was drawn, and takes the usual widths', async () => {
    await at('calm', 'fold', DESKTOP)
    expect(page()).toEqual({ w: 851, h: 882, radius: 26 })
    expect(host.prop('page', 'fold')).toBe(true)
    expect(host.prop('widths', 'options')).toEqual(['Phone', 'Fold, open', 'Computer', 'By hand'])
    expect(host.prop('widths', 'selected')).toBe(1)
    await host.select('widths', 2)
    expect(page()).toEqual({ w: 1440, h: 900, radius: 10 })
    expect(host.prop('page', 'fold')).toBe(false)
    await host.shortcut('1')
    expect(page()).toEqual({ w: 390, h: 844, radius: 34 })
  })
  it('says how large it is and how much of it is seen', async () => {
    await at('calm', 'fold', DESKTOP)
    await host.pageSays('page', 'frame', 851, 882, 0.839)
    expect([text('size'), text('scale')]).toEqual(['851 × 882', 'shown at 84%'])
    await host.pageSays('page', 'frame', 390, 740, 1)
    expect(text('scale')).toBe('real size')
  })
  it('still says how much of it is seen when the width it has already is taken again', async () => {
    await at('calm', 'fold', DESKTOP)
    await host.pageSays('page', 'frame', 851, 882, 0.839)
    await host.select('widths', 1)
    expect([page()?.w, text('scale')]).toEqual([851, 'shown at 84%'])
    // Another one says it again, and until then nothing is said of it.
    await host.select('widths', 0)
    expect(text('scale')).toBe('')
    await host.pageSays('page', 'frame', 390, 844, 0.73)
    for (const again of [() => host.select('widths', 0), () => host.shortcut('1')]) {
      await again()
      expect([page()?.w, text('scale')]).toEqual([390, 'shown at 73%'])
    }
  })
  it('keeps the width a person dragged it to, without beginning again', async () => {
    await at('calm', 'fold', DESKTOP)
    const before = node()
    const [w, h] = await host.resize('page', 640)
    expect(page()).toMatchObject({ w, h })
    expect(node()).toBe(before)
    const options = host.prop('widths', 'options') as string[]
    expect(options[host.prop('widths', 'selected') as number]).toBe('By hand')
    await host.select('widths', 0)
    expect(page()?.w).toBe(390)
    expect(host.prop('widths', 'options')).toEqual(['Phone', 'Fold, open', 'Computer', 'By hand'])
  })
  it('has By hand always there, last, so that no other one moves: taken, the size is the person’s to change', async () => {
    await at('calm', 'fold', DESKTOP)
    await host.select('widths', 3)
    expect(host.prop('widths', 'selected')).toBe(3)
    expect(page()?.w).toBe(851)
    await host.select('widths', 1)
    expect([host.prop('widths', 'selected'), page()?.w]).toEqual([1, 851])
    await host.select('widths', 3)
    await host.shortcut('1')
    expect([host.prop('widths', 'selected'), page()?.w]).toEqual([0, 390])
  })
  it('has a way back to the size it was drawn at when that is none of them', async () => {
    await play(only(sized('pay', 600, 800)), 'pay', DESKTOP)
    expect(page()).toMatchObject({ w: 600, h: 800 })
    expect(host.prop('widths', 'options')).toEqual(['As drawn', 'Phone', 'Fold, open', 'Computer', 'By hand'])
    await host.select('widths', 3)
    expect(page()?.w).toBe(1440)
    await host.select('widths', 0)
    expect(page()).toMatchObject({ w: 600, h: 800 })
  })
  it('scrolls a page that was drawn whole, taller than any device', async () => {
    await play(only(sized('pay', 390, 2600)), 'pay', DESKTOP)
    expect(page()).toMatchObject({ w: 390, h: 844 })
  })
  it('keeps the width when a link goes to another screen, and has its name', async () => {
    await at('calm', 'cart', DESKTOP)
    await host.select('widths', 1)
    await host.link('page', 'address.html')
    expect(page()?.w).toBe(851)
    expect(host.find({ type: 'Page' }).props?.title).toBe('Address')
  })
})

describe('when it can’t play, or is drawn again', () => {
  it('says that it is a picture', async () => {
    await at('calm', 'late')
    expect(words(host)).toContain('It is a picture. Only a page can be used.')
  })
  it('says that it is no longer there', async () => {
    await at('calm', 'nope')
    expect(words(host)).toContain('It is no longer on the canvas.')
  })
  it('says why it can’t be read, and reads again', async () => {
    const w = only(checkout('calm'), { broken: { 'canvas::get': { code: 'timeout', message: 'x' } } })
    await play(w, 'pay')
    expect(words(host)).toContain('Couldn’t read this screen')
    w.broken = {}
    await host.press('retry')
    expect(has('page')).toBe(true)
  })
  it('goes on with the page it has, and offers the new one', async () => {
    const w = await at('calm', 'pay')
    const [before, was] = [src(), node()]
    w.canvases[0].scene = w.canvases[0].scene.map((b) => (b.id === 'pay' ? { ...b, img: 'co-pay' } : b))
    await changed(host, 'checkout')
    expect([src(), node()]).toEqual([before, was])
    expect(host.toasts[host.toasts.length - 1]).toMatchObject({
      text: 'Payment was drawn again',
      action: 'Start again',
    })
  })
  it('begins the new one when the person says so', async () => {
    const w = await play(only(checkout('calm')), 'pay', PHONE, { ui: { toast: () => true } })
    const before = src()
    w.canvases[0].scene = w.canvases[0].scene.map((b) => (b.id === 'pay' ? { ...b, img: 'co-pay' } : b))
    await changed(host, 'checkout')
    expect(src()).not.toBe(before)
  })
  it('goes on when its canvas is deleted under it', async () => {
    const w = await at('calm', 'pay')
    const was = node()
    w.canvases = []
    await changed(host, 'checkout', 'canvas')
    expect(node()).toBe(was)
  })
})

describe('on a table', () => {
  it('plays above the fold, as wide as the phone, with the notes under it', async () => {
    await at('draft', 'pay', TABLE)
    expect(host.prop('stage', 'height')).toBe(414)
    expect(page()).toBeNull()
    expect(text('table-title')).toBe('Notes for the next round')
    expect(has('note-n1') || host.findAll({ type: 'Pin' }).length === 2).toBe(true)
    expect(text('send')).toBe('Send 2 notes')
    expect(['pill', 'widths'].some(has)).toBe(false)
  })
  it('never begins the page again when the phone is put down, opened or taken up', async () => {
    await at('draft', 'pay', FOLD)
    const was = node()
    await host.env(TABLE)
    expect(has('tabletop')).toBe(true)
    expect(node()).toBe(was)
    await host.env({ ...FOLD, posture: 'flat', hinge: null })
    expect(has('widths')).toBe(true)
    await host.env({ ...PHONE })
    expect(has('pill')).toBe(true)
    expect(node()).toBe(was)
  })
  it('adds a note on the screen that plays, and sends them all', async () => {
    const w = await at('draft', 'pay', TABLE)
    expect(host.prop('words', 'placeholder')).toBe('Note on Payment')
    await host.type('words', 'Say the saving in reais too.')
    await host.submit('words')
    await host.settle()
    expect(called(host, 'canvas::notes::add')).toEqual([
      { canvas_id: 'checkout', words: 'Say the saving in reais too.', board: 'pay' },
    ])
    expect(host.prop('words', 'value')).toBe('')
    expect(text('send')).toBe('Send 3 notes')
    await host.press('send')
    await host.settle()
    expect(w.canvases[0].drafts).toHaveLength(0)
    expect(text('table-title')).toBe('Your notes are with Checkout redesign')
    expect(words(host)).toContain('You can fold it and go')
    expect(has('send')).toBe(false)
  })
  it('says what the agent asks while it draws, and takes the answer below the fold', async () => {
    const w = only(checkout('sent'))
    const round = w.canvases[0].rounds.find((r) => r.status === 'drawing')
    const note = round?.notes[0]
    if (!note) throw new Error('no note')
    Object.assign(note, { state: 'asked', answer: 'Both are there.', question: 'With VAT?' })
    await play(w, 'pay', TABLE)
    const said = words(host)
    expect(said.indexOf('Both are there.')).toBeGreaterThan(-1)
    expect(said.indexOf('Both are there.')).toBeLessThan(said.indexOf('With VAT?'))
    expect(said).toContain('Asks you')
    await host.press(`reply-${note.id}`)
    expect(host.prop('words', 'placeholder')).toBe('Your answer')
    await host.type('words', 'Yes')
    await host.submit('words')
    await host.settle()
    expect(called(host, 'canvas::notes::add')[0]).toMatchObject({ words: 'Yes', reply_to: note.id })
  })
  it('goes to another screen, and keeps the note on the one it began on', async () => {
    await at('calm', 'pay', TABLE)
    expect(text('table-title')).toBe('Say what should change')
    await host.type('words', 'Smaller')
    await host.press('play-cart')
    expect(src()).toMatch(/^co-cart/)
    expect(host.prop('words', 'hint')).toBe('On Payment')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::add')).toMatchObject([{ board: 'pay' }])
    await host.type('words', 'Larger')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::add')[1]).toMatchObject({ board: 'cart' })
  })
  it('has only the screens that can be used, those of the same part first', async () => {
    await at('calm', 'fold', TABLE)
    const tags = host.findAll({ type: 'Card' }).map((c) => c.props?.testTag)
    expect(tags).toEqual(['play-fold', 'play-wide', 'play-cart', 'play-addr', 'play-pay', 'play-done'])
  })
  it('changes the words of a note that isn’t sent', async () => {
    await at('draft', 'pay', TABLE)
    const [first] = host.findAll({ type: 'Text' }).filter((n) => /^Ask only the postcode/.test(String(n.props?.text)))
    await host.press(first.id)
    expect(text('add')).toBe('Save')
    await host.type('words', 'Ask nothing but the postcode.')
    await host.press('add')
    await host.settle()
    expect(called(host, 'canvas::notes::edit')).toMatchObject([{ words: 'Ask nothing but the postcode.' }])
    expect(text('add')).toBe('Add')
  })
  it('has the note begun there on the surface too', async () => {
    host = await app(only(checkout('calm')), { env: TABLE })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('play')
    await host.tick(300)
    await host.type('words', 'Half a though')
    await host.press('stop')
    await host.tick(500)
    expect(host.prop('words', 'value')).toBe('Half a though')
  })
  it('has it all one under the other where there is no room beside', async () => {
    await at('draft', 'pay', { ...PHONE, posture: 'tabletop', hinge: { at: 420, size: 0 } })
    expect(host.prop('screens', 'axis')).toBe('horizontal')
    expect(text('send')).toBe('Send 2')
    expect(host.prop('send', 'a11yLabel')).toBe('Send 2 notes')
  })
})
