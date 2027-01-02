/** What the screens say: a refusal in words that help with the next thing, and no name that only a program knows. */

import { readFileSync } from 'node:fs'
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { CODES } from '../src/model/words'
import { app, called, calm, DESKTOP, FOLD, PHONE, words } from './fake'
import { acme, checkout, only, type Stage, world } from './world'

let host: TestHost
afterEach(() => {
  if (!host) return
  calm(host)
  host.dispose()
})
const errors = () => host.toasts.filter((t) => t.kind === 'error').map((t) => t.text)
const text = (tag: string) => host.prop(tag, 'text')

describe('a refusal', () => {
  /** The screens never ask for what is refused with these: they answer an agent's calls. */
  const AGENTS = ['not_once', 'unanswered', 'not_yours', 'INVALID_TIMEZONE']
  it('has words of its own, whatever the worker says no with', () => {
    const source = readFileSync(new URL('../../src/error.rs', import.meta.url), 'utf8')
    const all = [...source.matchAll(/pub const \w+: &str = "(\w+)"/g)].map(([, code]) => code)
    expect(all.length).toBeGreaterThan(15)
    expect(all.filter((code) => !CODES[code] && !AGENTS.includes(code))).toEqual([])
    // What one does next is in each of them.
    for (const [code, said] of Object.entries(CODES)) expect(`${code}: ${said}`).toMatch(/\. [A-Z]|, then |once it/)
  })
  it('of too many notes says what to do with them, and not that one is too long', async () => {
    const w = only(checkout('draft'))
    const [first] = w.canvases[0].drafts
    w.canvases[0].drafts = Array.from({ length: 500 }, (_, i) => ({ ...first, id: `d${i}`, n: i + 1 }))
    w.broken = {
      'canvas::notes::add': { code: 'too_big', message: 'x' },
      'canvas::notes::send': { code: 'too_big', message: 'x' },
    }
    host = await app(w, { env: DESKTOP })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('add-note')
    await host.press('surface', 'pay', 0.2, 0.2)
    await host.type('words', 'One more')
    await host.press('add')
    await host.press('send')
    await host.settle()
    expect(errors()).toEqual([
      'Couldn’t keep the note. A canvas keeps 500 notes at the most. Send these first, then add this one',
      'Couldn’t send the notes. The agent has 500 notes to read. Try again once it has',
    ])
    expect(host.prop('words', 'value')).toBe('One more')
  })
  it('of a note that is too long stays about the note', async () => {
    const w = only(checkout('draft'))
    w.broken = { 'canvas::notes::add': { code: 'too_big', message: 'x' } }
    host = await app(w, { env: DESKTOP })
    await host.mount('canvas', { id: 'checkout' } as never)
    await host.tick(300)
    await host.press('add-note')
    await host.press('surface', 'pay', 0.2, 0.2)
    await host.type('words', 'One more')
    await host.press('add')
    await host.settle()
    expect(errors()).toEqual(['Couldn’t keep the note. It is too long or too large. Make it smaller, then try again'])
  })
  it('of too many tags comes before they are sent, and nothing has to be typed again', async () => {
    const many = Array.from({ length: 21 }, (_, i) => `tag${i}`).join(', ')
    const asked: (string | undefined)[] = []
    host = await app(world(), {
      env: PHONE,
      ui: {
        actionMenu: (menu: { actions: { label: string }[] }) => menu.actions.findIndex((one) => one.label === 'Tags'),
        prompt: (one: { initial?: string }) => {
          asked.push(one.initial)
          return asked.length === 1 ? many : null
        },
      },
    } as never)
    await host.mount('shelf', { project: 'acme/shop' })
    await host.tick(300)
    await host.itemLongPress('canvases', 'checkout')
    await host.settle()
    expect(asked).toHaveLength(2)
    expect(asked[1]).toBe(many)
    expect(called(host, 'canvas::update')).toEqual([])
    expect(errors()).toEqual(['A canvas has 20 tags at the most, with 40 letters each. Make them fewer, or shorter'])
  })
})

describe('a name only a program knows', () => {
  const NAME = /\w+::\w+|canvas\.json|harness|session/
  it('isn’t in what goes to the Chat', async () => {
    const w = world({
      unreadable: Array.from({ length: 25 }, (_, i) => ({ canvas_id: `c${i}`, folder: `/srv/acme/c${i}`, why: 'cut' })),
    } as never)
    host = await app(w, { env: PHONE })
    await host.mount('root')
    await host.tick(300)
    await host.press('repair')
    await host.settle()
    const said = JSON.stringify(host.chats)
    expect(said).toContain('and 5 more: the list of this engine’s canvases has them all')
    expect(said).not.toMatch(NAME)
  })
  it('is on no page', async () => {
    for (const stage of ['born', 'draft', 'waiting', 'sent', 'done'] as Stage[])
      for (const [page, params] of [
        ['root', {}],
        ['canvas', { id: 'checkout' }],
        ['agent', { id: 'checkout' }],
        ['rounds', { id: 'checkout' }],
      ] as const) {
        host = await app(world({ canvases: acme(stage) }), { env: DESKTOP })
        await host.mount(page, params as never)
        await host.tick(300)
        expect(words(host).join(' | ')).not.toMatch(NAME)
        calm(host)
        host.dispose()
      }
    host = await app(world())
  })
})

describe('a button says all that has room', () => {
  const at = async (env: object, stage: Stage, page = 'canvas', params: object = {}, w = only(checkout(stage))) => {
    host = await app(w, { env })
    await host.mount(page, { id: 'checkout', ...params } as never)
    await host.tick(300)
  }
  const TABLET = { windowClass: 'wide', width: 1280, height: 800, platform: 'android' }
  const NARROW = { ...PHONE, width: 360 }
  const seen = (tags: string[]) => Object.fromEntries(tags.map((tag) => [tag, text(tag)]))
  it.each([
    ['a computer', DESKTOP, 'Hold to see it before', 'What it changed'],
    ['a small window of it', { ...DESKTOP, width: 720 }, 'Hold to see it before', 'What it changed'],
    ['a tablet', TABLET, 'Hold to see it before', 'What it changed'],
    ['a fold', FOLD, 'Hold: before', 'Its changes'],
  ])('beside a canvas, on %s', async (_, env, hold, compare) => {
    await at(env, 'done')
    expect(text('hold')).toBe(hold)
    // One learns to hold it from the button itself.
    expect(text('hold')).toMatch(/^Hold/)
    calm(host)
    host.dispose()
    await at(env, 'calm')
    await host.press('round-2')
    await host.settle()
    expect(text('what-changed')).toBe(compare)
  })
  it('while it is held: the round by its name, or by its number', async () => {
    for (const [env, held] of [
      [DESKTOP, 'As after Bigger screens'],
      [TABLET, 'As after round 3'],
      [FOLD, 'Round 3'],
    ] as const) {
      await at(env, 'done')
      await host.hold('hold', 'start')
      expect(text('hold')).toBe(held)
      await host.hold('hold', 'release')
      calm(host)
      host.dispose()
    }
    await at(DESKTOP, 'done')
  })
  it('under it, on every phone', async () => {
    for (const env of [PHONE, NARROW]) {
      await at(env, 'done')
      expect(seen(['hold', 'next'])).toEqual({ hold: 'Hold to see it before', next: 'Next, 2 of 3' })
      // Other words would move the button under the finger.
      await host.hold('hold', 'start')
      expect(text('hold')).toBe('Hold to see it before')
      await host.hold('hold', 'release')
      calm(host)
      host.dispose()
    }
    await at(PHONE, 'done')
  })
  it('on the page of who draws it', async () => {
    for (const [env, send] of [
      [DESKTOP, 'Send it the 2 notes'],
      [PHONE, 'Send it the 2 notes'],
      [TABLET, 'Send it the 2 notes'],
      [FOLD, 'Send 2 notes'],
    ] as const) {
      await at(env, 'draft', 'agent')
      await host.press('hand')
      await host.settle()
      expect(text('send-it')).toBe(send)
      calm(host)
      host.dispose()
    }
    await at(PHONE, 'draft', 'agent')
  })
})
