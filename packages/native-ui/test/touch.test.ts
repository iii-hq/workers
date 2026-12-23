/** What the app takes for the person's touch (catalogue 6, `micStart` and what a widget asks for): the harness refuses the rest. */
import { describe, expect, it } from 'vitest'
import { createTestHost, type TestHost, type TestHostOptions } from '../src/testing/index.mjs'
import { fixture, mounted } from './helpers'

const calls = { 'demo::sound': null }
const open = (options: Partial<TestHostOptions> = {}) => mounted('touch', { calls, micAllowed: true, ...options })
const log = (h: TestHost) => String(h.prop('log', 'text') ?? '')
/** The script asks for a recording by itself. */
const again = (h: TestHost) => h.emitObserved('demo::again', null)

describe("the person's touch", () => {
  it.each<[string, (h: TestHost) => Promise<void>]>([
    ['press', (h) => h.press('press')],
    ['long', (h) => h.longPress('press')],
    ['start', (h) => h.hold('hold', 'start')],
    ['shortcut', (h) => h.shortcut('t')],
    ['slider', (h) => h.slide('slider', 4)],
    ['dial', (h) => h.slide('dial', 60)],
    ['time', (h) => h.pick('time', '10:30')],
    ['switch', (h) => h.toggle('switch')],
    ['option', (h) => h.select('options', 1)],
    ['link', (h) => h.link('text', 'https://acme.test')],
    ['drop', (h) => h.drop('rows', 'a', 1)],
    ['row', (h) => h.itemPress('rows', 'b', 'row')],
  ])('starts a recording: %s', async (what, act) => {
    const h = await open()
    await act(h)
    expect(h.recordings).toHaveLength(1)
    await h.endRecording('interrupted')
    expect(log(h).split(', ').at(-1)).toBe(`${what} interrupted`)
  })

  it('is no word typed, nor its submit, nor a scroll, nor a value edited or on the way to the one chosen', async () => {
    const h = await open()
    await h.type('field', 'a')
    await h.submit('field')
    await h.select('lanes', 1)
    await h.select('scroll', 1)
    await h.edit('value', ['on'], true)
    expect(log(h)).toBe('typed forbidden, submit forbidden, lane forbidden, scroll forbidden, edit forbidden')
    expect(h.recordings).toEqual([])
    await h.slide('slider', [3, 5])
    await h.endRecording()
    await h.slide('dial', 60)
    expect(log(h)).toMatch(/, slid forbidden, slid forbidden, slider stopped, turned forbidden$/)
    expect(h.recordings).toHaveLength(2)
  })

  it('is a yes, an item of a menu or the button of a toast, from when it is given, and no other answer', async () => {
    let answer: (v: never) => void = () => {}
    const later = () => new Promise<never>((done) => (answer = done))
    const h = await open({ ui: { confirm: later, actionMenu: later, prompt: later, toast: later } })
    const answered = async (button: string, value: unknown) => {
      await h.press(button)
      await h.tick(8000)
      answer(value as never)
      await h.settle()
      if (h.recordings.at(-1)?.ended === null) await h.endRecording('interrupted')
      return log(h).split(', ').at(-1)
    }
    expect(await answered('yes', true)).toBe('yes interrupted')
    expect(await answered('no', false)).toBe('no forbidden')
    expect(await answered('menu', 0)).toBe('item interrupted')
    expect(await answered('menu', -1)).toBe('none forbidden')
    expect(await answered('name', 'Ana')).toBe('name forbidden')
    expect(await answered('toast', true)).toBe('button interrupted')
    expect(await answered('toast', false)).toBe('gone forbidden')
  })

  it('starts one recording at most, and is used up by a no', async () => {
    const h = await open()
    await h.press('twice')
    expect(log(h)).toBe('second forbidden')
    await h.endRecording('interrupted')
    await again(h)
    expect(log(h)).toBe('second forbidden, first interrupted, again forbidden')
    await h.press('stop')
    await h.tick(1000)
    expect(log(h)).toMatch(/, after forbidden$/)
    const no = await open({ micAllowed: false, ui: { mic: () => false } })
    await no.press('twice')
    expect(log(no)).toBe('second forbidden, first denied')
    await again(no)
    expect(log(no)).toBe('second forbidden, first denied, again forbidden')
  })

  it('is left by a start that finds a recording running', async () => {
    const h = await open()
    await h.press('press')
    await h.press('press')
    expect(log(h)).toBe('press busy')
    await h.endRecording('interrupted')
    await again(h)
    expect(h.recordings).toHaveLength(2)
    await h.endRecording('interrupted')
    await again(h)
    expect(log(h)).toBe('press busy, press interrupted, again interrupted, again forbidden')
  })

  it('lasts 5 s, and no Stop of the app or change of page', async () => {
    const h = await open()
    await h.press('nothing')
    await h.tick(5001)
    await again(h)
    expect(log(h)).toBe('again forbidden')
    await h.press('press')
    await h.press('nothing')
    await h.endRecording()
    await again(h)
    expect(log(h)).toBe('again forbidden, press stopped, again forbidden')
    await h.press('nothing')
    await h.env({ visible: false })
    await h.env({ visible: true })
    await again(h)
    expect(h.recordings).toHaveLength(1)
    await h.press('nothing')
    await h.tick(5000)
    await again(h)
    expect(h.recordings).toHaveLength(2)
  })

  it('stays on the page it was made on', async () => {
    const h = await open()
    await h.press('push')
    expect(log(h)).toBe('mount forbidden')
    await h.press('back')
    await again(h)
    expect(log(h)).toBe('mount forbidden, again forbidden')
    await h.press('replace')
    expect(h.prop('talk-log', 'text')).toBe('mount forbidden, again forbidden, mount forbidden')
    expect(h.recordings).toEqual([])
  })

  it('is no end of a hold for the microphone, and is one for a widget that opens the Chat', async () => {
    const h = await open()
    await h.hold('let-go', ['start', 'release'])
    expect(log(h)).toBe('release forbidden')
    await h.hold('let-go', ['start', 'out', 'cancel'])
    expect(log(h)).toBe('release forbidden, cancel forbidden')
    // Another touch meanwhile stays.
    await h.hold('let-go', 'start')
    await h.press('nothing')
    await h.hold('let-go', 'release')
    expect(h.recordings).toHaveLength(1)
    const home = await createTestHost({ bundle: await fixture('touch'), calls })
    await home.mountWidget('ask')
    await home.hold('w-hold', 'start')
    await home.tick(8000)
    await home.hold('w-hold', 'release')
    expect(home.chats).toEqual([{ text: 'release' }])
    await home.tick(5001)
    await home.hold('w-hold', ['start', 'out', 'cancel'])
    expect(home.prop('w-log', 'text')).toMatch(/^release went, out went, cancel forbidden$/)
  })

  it('goes with a hold that ends because its button went, and another touch stays', async () => {
    const h = await open()
    await h.hold('hides', 'start')
    await h.emitObserved('demo::hide', null)
    expect(log(h)).toBe('cancel forbidden')
    const other = await open()
    await other.hold('hides', 'start')
    await other.press('nothing')
    await other.emitObserved('demo::hide', null)
    expect(other.recordings).toHaveLength(1)
    const home = await createTestHost({ bundle: await fixture('touch'), calls, micAllowed: true })
    await home.mountWidget('ask')
    await home.hold('w-hides', 'start')
    expect(home.prop('w-log', 'text')).toBe('w forbidden, cancel forbidden')
    expect(home.chats).toEqual([])
  })

  it('goes with the page or the widget it was made on, and with no other', async () => {
    const h = await open()
    const inst = await h.mountWidget('ask')
    await h.hold('w-hold', ['start', 'release'])
    await h.press('nothing')
    await h.unmountWidget(inst)
    await again(h)
    expect(h.recordings).toHaveLength(1)
    const home = await open()
    const cell = await home.mountWidget('ask')
    await home.press('w-toast')
    await home.unmountWidget(cell)
    await again(home)
    expect(log(home)).toBe('toast went, again forbidden')
  })

  it('opens the app from a widget, and records nothing in the page that opens', async () => {
    const h = await createTestHost({ bundle: await fixture('touch'), calls })
    await h.mountWidget('ask')
    await h.press('w-open')
    expect(h.deck.map((c) => c.name)).toEqual(['root', 'talk'])
    expect(h.prop('talk-log', 'text')).toBe('mount forbidden')
  })

  it('is the button of a toast for a widget, with no page open', async () => {
    let tap = (_yes: boolean) => {}
    const ui = { toast: () => new Promise<boolean>((done) => (tap = done)) }
    const h = await createTestHost({ bundle: await fixture('touch'), calls, ui })
    await h.mountWidget('ask')
    for (const [yes, says] of [
      [false, 'toast forbidden'],
      [true, 'toast went'],
    ] as const) {
      await h.press('w-toast')
      await h.tick(6000)
      tap(yes)
      await h.settle()
      expect(h.prop('w-log', 'text')).toMatch(new RegExp(`${says}$`))
    }
    expect(h.chats).toEqual([{ text: 'toast' }])
  })

  it('is used up by a recording, for what a widget asks too', async () => {
    const h = await createTestHost({ bundle: await fixture('touch'), calls, micAllowed: true })
    await h.mountWidget('ask')
    await h.press('w-both')
    expect(h.recordings).toHaveLength(1)
    expect(h.prop('w-log', 'text')).toBe('both forbidden')
    expect(h.chats).toEqual([])
  })

  it('is no pull to refresh of a widget', async () => {
    const h = await createTestHost({ bundle: await fixture('touch'), calls })
    await h.mountWidget('ask')
    await h.emit('w-scroll', 'refresh')
    expect(h.prop('w-log', 'text')).toBe('refresh forbidden')
    expect(h.deck).toEqual([])
  })
})
