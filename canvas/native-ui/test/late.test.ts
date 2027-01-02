/**
 * What a person does while the worker hasn't answered: in every one of these the words end up somewhere, and an answer
 * settles only what was asked with it. The answer comes late, says no, or never comes.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, called, calm, DESKTOP, FOLD, Held, PHONE, words } from './fake'
import { checkout, only, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const ADD = 'canvas::notes::add'
const EDIT = 'canvas::notes::edit'
const REMOVE = 'canvas::notes::remove'
const SEND = 'canvas::notes::send'
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)
const said = () => words(host).join(' | ')
const field = () => (has('words') ? host.prop('words', 'value') : null)
const errors = () => host.toasts.filter((t) => t.kind === 'error').map((t) => t.text)
const drafts = (w: World) => w.canvases[0].drafts.map((n) => n.words)
const ONE = 'Ask only the postcode. The street comes from it.'
const TWO = 'Show the Pix price here, not at the end.'

async function open(fns: string[], env: object = DESKTOP, w = only(checkout('draft')), options: object = {}) {
  const hold = new Held(fns)
  host = await app(w, { env, hold, ...options })
  await host.mount('canvas', { id: w.canvases[0].id } as never)
  await host.tick(300)
  return { w, answers: (fn: string) => hold.let(host, fn).then(() => host.tick(500)) }
}
const write = async (text: string, on = 'pay', x = 0.72, y = 0.52) => {
  for (const begin of ['note', 'add-note']) if (has(begin)) await host.press(begin)
  await host.press('surface', on, x, y)
  await host.type('words', text)
}
const elsewhere = () => host.press('surface', 'addr', 0.2, 0.3)

for (const [where, env] of [
  ['a computer', DESKTOP],
  ['a fold', FOLD],
  ['a phone', PHONE],
] as const)
  describe(`while a note is being kept, on ${where}`, () => {
    it('what is written on stays when another place is pointed at, as a change of the note', async () => {
      const { w, answers } = await open([ADD], env)
      await write('Smaller')
      await host.press('add')
      await host.type('words', 'Smaller, and lower')
      await elsewhere()
      await answers(ADD)
      expect(drafts(w)).toEqual([ONE, TWO, 'Smaller'])
      expect(said()).toContain('Smaller, and lower | Not finished, Payment')
      expect(JSON.stringify([...host.storage])).toContain('Smaller, and lower')
      await host.press('go-on')
      expect(field()).toBe('Smaller, and lower')
      await host.press('add')
      await host.settle()
      expect(drafts(w)).toEqual([ONE, TWO, 'Smaller, and lower'])
      expect(has('waits')).toBe(false)
    })
    it('nothing is left to wait when nothing was written on', async () => {
      const { w, answers } = await open([ADD], env)
      await write('Smaller')
      await host.press('add')
      await elsewhere()
      await answers(ADD)
      expect(drafts(w)).toEqual([ONE, TWO, 'Smaller'])
      expect(said()).not.toContain('Not finished')
      expect(JSON.stringify([...host.storage])).not.toContain('Smaller')
    })
    it('what is written elsewhere is another note', async () => {
      const { w, answers } = await open([ADD], env)
      await write('Smaller')
      await host.press('add')
      await write('Only the city', 'addr', 0.2, 0.3)
      await answers(ADD)
      expect(field()).toBe('Only the city')
      await host.press('add')
      await answers(ADD)
      expect(drafts(w)).toEqual([ONE, TWO, 'Smaller', 'Only the city'])
    })
    it('all of it stays when the worker says no, there and elsewhere', async () => {
      const { w } = await open([], env)
      w.broken = { [ADD]: { code: 'busy', message: 'x' } }
      await write('Smaller')
      await host.press('add')
      await host.type('words', 'Smaller, and lower')
      await elsewhere()
      await host.settle()
      expect(errors()).toEqual(['Couldn’t keep the note. The engine is busy. Try again in a moment'])
      expect(said()).toContain('Smaller, and lower | Not finished, Payment')
      expect(drafts(w)).toEqual([ONE, TWO])
    })
    it('and when no answer ever comes, the note is found, and what was written on is kept', async () => {
      const { w } = await open([ADD], env)
      await write('Smaller')
      await host.press('add')
      await host.type('words', 'Smaller, and lower')
      await elsewhere()
      await host.tick(31_000)
      await host.settle()
      expect(errors()).toEqual([])
      expect(drafts(w)).toEqual([ONE, TWO, 'Smaller'])
      expect(said()).toContain('Smaller, and lower | Not finished, Payment')
    })
  })

describe('while a change of a note is being kept', () => {
  it('what is written on is another change of the same note', async () => {
    const { w, answers } = await open([EDIT])
    await host.open('surface', 'n1')
    await host.type('words', 'Only the postcode')
    await host.press('add')
    await host.type('words', 'Only the postcode, please')
    await elsewhere()
    await answers(EDIT)
    expect(drafts(w)[0]).toBe('Only the postcode')
    expect(said()).toContain('Only the postcode, please | Not finished, Address')
    await host.open('surface', 'n1')
    expect(field()).toBe('Only the postcode, please')
  })
  it('and a note that went meanwhile gets a new one, once', async () => {
    const { w } = await open([])
    await host.open('surface', 'n1')
    await host.type('words', 'Only the postcode')
    // Sent by another device, and nobody was told yet.
    w.canvases[0].drafts = w.canvases[0].drafts.filter((n) => n.id !== 'n1')
    await host.press('add')
    await host.settle()
    expect(errors()).toEqual([])
    expect(drafts(w)).toEqual([TWO, 'Only the postcode'])
    expect(has('words')).toBe(false)
  })
  it('nothing is asked when nothing was changed', async () => {
    await open([])
    await host.open('surface', 'n1')
    await host.press('add')
    await host.settle()
    expect(called(host, EDIT)).toEqual([])
    expect(has('words')).toBe(false)
  })
  it('an emptied field is for another note', async () => {
    const { w, answers } = await open([ADD])
    await write('Smaller')
    await host.press('add')
    await host.type('words', '')
    await answers(ADD)
    await host.type('words', 'Lower')
    await host.press('add')
    await answers(ADD)
    expect(drafts(w)).toEqual([ONE, TWO, 'Smaller', 'Lower'])
  })
})

describe('while the notes go out', () => {
  it('what is written stays in the field, and is still written on when the answer comes', async () => {
    const { w, answers } = await open([SEND])
    await write('For the next one')
    await host.press('send')
    await host.type('words', 'For the next one, bigger')
    const before = host.findAll('words')[0].id
    await answers(SEND)
    expect(w.canvases[0].rounds.at(-1)?.notes.map((n) => n.words)).toEqual([ONE, TWO])
    expect(field()).toBe('For the next one, bigger')
    // The same field: one that is made anew takes the keyboard away.
    expect(host.findAll('words')[0].id).toBe(before)
  })
  it('and pointing that began after the press goes on', async () => {
    const { answers } = await open([SEND], PHONE)
    await host.press('send')
    await host.press('note')
    await answers(SEND)
    expect(host.prop('surface', 'mode')).toBe('point')
  })
  it('a note that is saved waits its turn, and its button shows it', async () => {
    const { w, answers } = await open([SEND])
    await write('One more')
    await host.press('send')
    expect(host.prop('send', 'loading')).toBe(true)
    expect(host.prop('add', 'loading')).toBeFalsy()
    await host.press('add')
    expect(host.prop('add', 'loading')).toBe(true)
    expect(called(host, ADD)).toEqual([])
    await answers(SEND)
    expect(called(host, ADD).map((p) => p.words)).toEqual(['One more'])
    expect(w.canvases[0].rounds.at(-1)?.notes).toHaveLength(2)
    expect(drafts(w)).toEqual(['One more'])
    expect(has('words')).toBe(false)
  })
  it('one that is written on while it waits keeps the rest, and one that is cancelled isn’t added', async () => {
    const { w, answers } = await open([SEND])
    await write('One more')
    await host.press('send')
    await host.press('add')
    await host.type('words', 'One more, bigger')
    await answers(SEND)
    expect(drafts(w)).toEqual(['One more'])
    expect(field()).toBe('One more, bigger')
    await host.press('send')
    await host.press('add')
    await host.press('cancel')
    await answers(SEND)
    expect(called(host, EDIT)).toEqual([])
    expect(called(host, ADD)).toHaveLength(1)
    expect(drafts(w)).toEqual([])
  })
  it('the key is no other way: pressed again and again it adds one note', async () => {
    const { w, answers } = await open([SEND])
    await host.press('send')
    await write('One more')
    for (let i = 0; i < 4; i++) await host.shortcut('mod+enter')
    await answers(SEND)
    expect(drafts(w)).toEqual(['One more'])
    expect(called(host, SEND)).toHaveLength(1)
  })
  it('sending waits for a note that is being kept, and takes it along', async () => {
    const { w, answers } = await open([ADD])
    await write('One more')
    await host.press('add')
    await host.press('send')
    expect(called(host, SEND)).toEqual([])
    await answers(ADD)
    expect(w.canvases[0].rounds.at(-1)?.notes.map((n) => n.words)).toEqual([ONE, TWO, 'One more'])
  })
  it('a send that fails leaves the field, and the one that waits is added', async () => {
    const { w } = await open([])
    w.broken = { [SEND]: { code: 'disk', message: 'x' } }
    await write('One more')
    await host.press('send')
    await host.press('add')
    await host.settle()
    expect(errors()).toHaveLength(1)
    expect(drafts(w)).toEqual([ONE, TWO, 'One more'])
  })
})

describe('a send whose answer never comes', () => {
  const other = (w: World) => {
    w.canvases[0].drafts.push({ ...checkout('draft').drafts[0], id: 'other', words: 'From the other device' })
  }
  it('is no failure when another device wrote a note meanwhile', async () => {
    const { w } = await open([SEND])
    await host.press('send')
    other(w)
    await host.tick(31_000)
    await host.settle()
    expect(errors()).toEqual([])
    expect(w.canvases[0].rounds).toHaveLength(4)
    expect(drafts(w)).toEqual(['From the other device'])
    await host.press('send')
    await host.tick(31_000)
    expect(w.canvases[0].rounds.at(-1)?.notes.map((n) => n.words)).toEqual(['From the other device'])
  })
  it('nor when the agent is done with the round by then', async () => {
    const { w } = await open([SEND])
    await host.press('send')
    other(w)
    Object.assign(w.canvases[0].rounds[3], { status: 'done', done_at: host.clock, after: w.canvases[0].scene })
    await host.tick(31_000)
    await host.settle()
    expect(errors()).toEqual([])
  })
  it('and is one when the notes are still there, whatever round there is', async () => {
    const { w } = await open([], DESKTOP, only(checkout('draft')))
    w.broken = { [SEND]: { code: 'timeout', message: 'x' } }
    w.canvases[0].rounds.push({
      ...checkout('waiting').rounds[3],
      notes: [{ ...checkout('draft').drafts[0], id: 'x' }],
    })
    await host.press('send')
    await host.settle()
    expect(errors()).toEqual(['Couldn’t send the notes. No answer came in time. Try again'])
  })
  it('is no failure on Home either', async () => {
    const w = only(checkout('draft'))
    host = await app(w, { hold: new Held([SEND]) })
    await host.mountWidget('current', {} as never, { size: 'M', w: 320, h: 112 })
    await host.tick(300)
    await host.press('current-send')
    other(w)
    await host.tick(31_000)
    await host.settle()
    expect(errors()).toEqual([])
  })
})

describe('while a note is being taken off', () => {
  it('words that change it stay, and are a note of their own', async () => {
    const { w, answers } = await open([REMOVE])
    await host.open('surface', 'n1')
    await host.type('words', 'Only the postcode')
    await elsewhere()
    await host.press('remove-n1')
    expect(host.prop('remove-n1', 'enabled')).toBe(false)
    await answers(REMOVE)
    expect(drafts(w)).toEqual([TWO])
    expect(said()).toContain('Only the postcode | Not finished, Address')
    const pins = host.prop('surface', 'pins') as { id: string }[]
    await host.open('surface', pins.find((p) => p.id === 'note n1')?.id as string)
    expect(field()).toBe('Only the postcode')
    await host.press('add')
    await host.settle()
    expect(drafts(w)).toEqual([TWO, 'Only the postcode'])
  })
  it('a field that says nothing new of it closes', async () => {
    const { answers } = await open([REMOVE])
    await host.open('surface', 'n1')
    await host.press('remove-n1')
    await answers(REMOVE)
    expect(has('words')).toBe(false)
  })
  it('the others are sent without it', async () => {
    const { w, answers } = await open([REMOVE])
    await host.press('remove-n1')
    await host.press('send')
    expect(called(host, SEND)).toEqual([])
    await answers(REMOVE)
    expect(w.canvases[0].rounds.at(-1)?.notes.map((n) => n.words)).toEqual([TWO])
  })
  it('it is off when no answer comes, and isn’t when it is still there', async () => {
    const { w } = await open([REMOVE])
    await host.press('remove-n1')
    await host.tick(31_000)
    await host.settle()
    expect(errors()).toEqual([])
    expect(drafts(w)).toEqual([TWO])
    w.broken = { [REMOVE]: { code: 'timeout', message: 'x' } }
    await host.press('remove-n2')
    await host.settle()
    expect(errors()).toEqual(['Couldn’t take the note off. No answer came in time. Try again'])
  })
  it('one that was sent already is said to be', async () => {
    const { w } = await open([])
    w.broken = { [REMOVE]: { code: 'bad_request', message: 'this note was sent already' } }
    await host.press('remove-n1')
    await host.settle()
    expect(errors()).toEqual(['Couldn’t take the note off. It was sent or taken off already'])
  })
})

describe('the app closed before the answer', () => {
  it('a note that was kept after all isn’t asked for again; what was written on is', async () => {
    for (const [last, left] of [
      ['Smaller', false],
      ['Smaller, and lower', true],
    ] as const) {
      const { w } = await open([ADD])
      await write('Smaller')
      await host.press('add')
      await host.type('words', last)
      await host.tick(500)
      const storage = Object.fromEntries(host.storage)
      expect(JSON.stringify(storage)).toContain(last)
      host.dispose()
      await open([], PHONE, w, { storage })
      expect(drafts(w)).toContain('Smaller')
      expect(field()).toBe(left ? last : null)
      if (!left) host.dispose()
    }
  })
  it('the page left before it, the device forgets what was kept', async () => {
    const { w, answers } = await open([ADD])
    await write('Smaller')
    await host.press('add')
    await host.tick(500)
    expect(JSON.stringify([...host.storage])).toContain('Smaller')
    await host.unmount((host.deck[host.deck.length - 1] as { inst: number }).inst)
    await answers(ADD)
    expect(drafts(w)).toContain('Smaller')
    expect(JSON.stringify([...host.storage])).not.toContain('Smaller')
  })
})
