/**
 * Words an agent wrote stand over buttons on a phone: however long they are and however large the letters, the buttons
 * are whole on the screen and the screens above keep their place.
 */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, calm, FOLD, PHONE } from './fake'
import { heights, type Node } from './letters'
import { checkout, only, type Stage, type World } from './world'

let host: TestHost
afterEach(() => {
  calm(host)
  host.dispose()
})
const shut = () => {
  calm(host)
  host.dispose()
}
const has = (tag: string) => host.findAll(tag).some((n) => n.props?.visible !== false)

const SAID = 'The total stays in view while the list scrolls, and it says what the delivery costs. '
const said = (n: number) =>
  SAID.repeat(Math.ceil(n / SAID.length))
    .slice(0, n - 1)
    .trim()
    .padEnd(n, '.')
const QUESTION = 'Should it say so on the last step too?'
/** The window of a small phone and of a usual one, less what the system takes at both ends. */
const PHONES = { '360 × 640': { ...PHONE, width: 360, height: 606 }, usual: { ...PHONE, height: 790 } }
type Env = { width: number; height: number }

/** The canvas with an answer of so many letters to its second note, the last of them with a question. */
function answered(letters: number, asks: boolean, drafts = 0, stage: Stage = 'done'): World {
  const w = only({ ...checkout(stage), seen: 3 })
  const [canvas] = w.canvases
  for (const note of canvas.rounds[3].notes)
    Object.assign(note, { answer: said(letters), ...(asks ? { state: 'asked', question: QUESTION } : {}) })
  canvas.drafts = checkout('draft')
    .drafts.slice(0, drafts)
    .map((note) => ({ ...note, id: `next-${note.id}` }))
  return w
}
async function open(page: string, w: World, env: Env, params: object = {}): Promise<void> {
  host = await app(w, { env })
  await host.mount(page, { id: 'checkout', ...params } as never)
  await host.tick(300)
}
const laid = (env: Env, times: number) => heights(host.tree() as Node, env.width, env.height, times)
const TIMES = [1, 1.6, 2]
/** What the screens keep of the window: a quarter, and less with the largest letters, on the smallest phone most of all. */
const least = (env: Env, times: number) =>
  env.height > 700 ? (times > 1.6 ? 0.2 : 0.25) : ({ 1: 0.3, 1.6: 0.2, 2: 0.145 }[times] as number)
/** Nothing is cut under the words, and the screens keep their part, less what they `give`. */
function stands(env: Env, buttons: string[], surface = 'surface', give = 0): void {
  for (const times of TIMES) {
    const all = laid(env, times)
    const cut = [...all.keys()].filter((tag) => tag.startsWith('cut '))
    expect([times, ...cut]).toEqual([times])
    for (const tag of buttons) expect([times, tag, all.has(tag)]).toEqual([times, tag, true])
    const share = (all.get(surface) ?? 0) / env.height
    expect(share, `${surface} with letters ${times}`).toBeGreaterThanOrEqual(least(env, times) - give)
    // As tall as the words may get, about.
    expect((all.get('under-words') ?? 0) / env.height).toBeLessThanOrEqual(0.46)
  }
}

describe.each(Object.entries(PHONES))('on a phone, %s', (_, env) => {
  for (const letters of [40, 400, 900, 4000])
    for (const asks of [false, true])
      it(`an answer of ${letters} letters${asks ? ' with a question' : ''} leaves its buttons on the screen`, async () => {
        for (const drafts of [0, 2]) {
          await open('canvas', answered(letters, asks, drafts), env)
          stands(env, ['hold', 'next', ...(drafts ? ['see-unsent'] : [])])
          await host.press('next')
          await host.press('next')
          await host.tick(300)
          stands(env, ['hold', 'good'])
          shut()
        }
        await open('canvas', answered(letters, asks), env)
        // All of it is there to be read.
        expect(host.findAll({ type: 'Text' }).some((n) => n.props?.text === said(letters))).toBe(true)
      })
  it('a usual answer stands there as it always did', async () => {
    for (const letters of [40, 90, 150, 200, 280])
      for (const asks of [false, true])
        for (const drafts of [0, 2]) {
          await open('canvas', answered(letters, asks, drafts), env)
          const at = laid(env, 1).get('under-words') as number
          const note = host.find('note-n1') as unknown as Node
          const tall = heights({ type: 'Column', slots: { a: [note] } }, env.width - 32, 9999, 1).get(
            'note-n1',
          ) as number
          // Nothing of it is out of sight with the usual letters, and nothing is empty under it.
          const empty = at - tall - (host.find('under-words')?.type === 'Scroll' ? 0 : 10)
          if (at / env.height < 0.3)
            expect([letters, asks, drafts, Math.abs(empty) <= 22]).toEqual([letters, asks, drafts, true])
          expect(empty).toBeLessThanOrEqual(22)
          shut()
        }
    await open('canvas', answered(40, false), env)
  })
  it('the next note is read from its beginning', async () => {
    await open('canvas', answered(4000, false), env)
    const before = host.find('under-words')
    expect(before?.type).toBe('Scroll')
    await host.press('next')
    await host.tick(300)
    expect(host.find('under-words')?.type).toBe('Scroll')
    expect(host.find('under-words')?.id).not.toBe(before?.id)
  })
  it.each([40, 400, 900, 4000])('a question of %i letters leaves the field and its buttons there', async (letters) => {
    const w = answered(40, true)
    for (const note of w.canvases[0].rounds[3].notes) note.question = said(letters)
    await open('canvas', w, env)
    await host.press(`reply-${w.canvases[0].rounds[3].notes[0].id}`)
    await host.type('words', 'Yes')
    await host.tick(300)
    expect(host.prop('asked', 'text')).toBe(said(letters))
    stands(env, ['words', 'cancel', 'add'])
    // The keyboard takes the most of it: the field stays the same one, and what one writes with is there.
    const [field, over] = [host.find('words')?.id, host.find('under-words')?.id]
    await host.env({ height: Math.round(env.height * 0.55) } as never)
    await host.tick(300)
    // So does the question over it, where it was scrolled to.
    expect([host.find('words')?.id, host.find('under-words')?.id]).toEqual([field, over])
    for (const times of [1, 1.6]) {
      const all = laid({ ...env, height: Math.round(env.height * 0.55) }, times)
      expect([...all.keys()].filter((tag) => tag.startsWith('cut '))).toEqual([])
      expect(all.get('add')).toBe(44)
    }
  })
  it.each([40, 400, 4000])('what a round did, in %i letters, does too', async (letters) => {
    const w = only({ ...checkout('done'), seen: 3 })
    Object.assign(w.canvases[0].rounds[3], { notes: [], kind: 'asked', summary: said(letters) })
    await open('canvas', w, env)
    expect([host.prop('summary', 'text'), host.prop('summary', 'maxLines')]).toEqual([said(letters), undefined])
    stands(env, ['hold', 'good'])
  })
  it.each([40, 400, 4000])('so do answers of %i letters while others are drawn', async (letters) => {
    for (const drafts of [0, 2]) {
      await open('canvas', answered(letters, true, drafts, 'sent'), env)
      expect(has('under-way')).toBe(true)
      stands(env, ['add-note', ...(drafts ? ['send'] : [])])
      shut()
    }
    await open('canvas', answered(40, false), env)
  })
  it('and an agent that says nothing for long', async () => {
    for (const drafts of [0, 2]) {
      const w = answered(400, true, drafts, 'sent')
      Object.assign(w.canvases[0].rounds[3], { stuck: true, busySince: 1 })
      await open('canvas', w, env)
      expect(has('stuck')).toBe(true)
      stands(env, ['add-note', ...(drafts ? ['send'] : [])])
      shut()
    }
    await open('canvas', answered(40, false), env)
  })
  it.each([40, 400, 4000])('and answers of %i letters on the page of a round', async (letters) => {
    for (const asks of [false, true]) {
      await open('round', answered(letters, asks), env, { round: 4, board: 'pay' })
      stands(env, ['turn', 'note'], 'compare')
      shut()
    }
    await open('canvas', answered(40, false), env)
  })
  it('a question over the notes for the next round does', async () => {
    for (const drafts of [0, 2]) {
      const w = answered(40, true, drafts)
      w.canvases[0].seen = 4
      for (const note of w.canvases[0].rounds[3].notes) note.question = said(900)
      await open('canvas', w, env)
      // Its third line comes from them.
      stands(env, ['play', ...(drafts ? ['send'] : [])], 'surface', 0.015)
      shut()
    }
    await open('canvas', answered(40, false), env)
  })
})

it('a short answer is read without a scroll, however large the letters are', async () => {
  const env = PHONES.usual
  for (const letters of [40, 80]) {
    await open('canvas', answered(letters, false), env)
    const note = host.find('note-n1') as unknown as Node
    for (const times of TIMES) {
      const tall = heights({ type: 'Column', slots: { a: [note] } }, env.width - 32, 9999, times).get('note-n1')
      expect([letters, times, (laid(env, times).get('under-words') ?? 0) >= (tall ?? 9999)]).toEqual([
        letters,
        times,
        true,
      ])
    }
    shut()
  }
  await open('canvas', answered(40, false), env)
})

describe('on a fold', () => {
  const HINGE = { at: 414, size: 24 }
  it.each([
    40, 900, 4000,
  ])('that stands on a table, words of %i letters leave the field and its buttons', async (letters) => {
    const env = { ...FOLD, width: 882, height: 851, posture: 'tabletop', hinge: HINGE } as unknown as Env
    for (const stage of ['done', 'sent'] as const) {
      const w = answered(letters, true, 0, stage)
      for (const note of w.canvases[0].rounds[3].notes) note.question = said(letters)
      if (stage === 'done') w.canvases[0].seen = 4
      await open('play', w, env, { board: 'pay' })
      for (const times of TIMES) {
        // The half under the hinge.
        const table = host.find('tabletop') as unknown as Node
        const all = heights({ type: 'Column', slots: { a: [table] } }, env.width, env.height - 414 - 24, times)
        expect([...all.keys()].filter((tag) => tag.startsWith('cut '))).toEqual([])
        expect([all.get('add'), all.get('stop')]).toEqual([44, 44])
      }
      shut()
    }
    await open('canvas', answered(40, false), env)
  })
  it.each([40, 900, 4000])('held as a book, words of %i letters leave both buttons', async (letters) => {
    const env = { ...FOLD, posture: 'book', hinge: { at: 353.5, size: 0 } } as unknown as Env
    await open('round', answered(letters, true), env, { round: 4, board: 'pay' })
    expect([host.prop('now-said', 'text'), host.prop('now-said', 'maxLines')]).toEqual([said(letters), undefined])
    for (const times of TIMES) {
      const all = laid(env, times)
      expect([...all.keys()].filter((tag) => tag.startsWith('cut '))).toEqual([])
      expect((all.get('compare') ?? 0) / env.height).toBeGreaterThanOrEqual(0.25)
      expect([all.get('turn'), all.get('next')]).toEqual([44, 44])
    }
  })
})
