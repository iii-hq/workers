/** What the person chose is what is done, and what is said is what was done, whatever others change meanwhile. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, memoryOf, NOW, SHOP, SITE, YOU } from './data'
import { answersOf, app, called, elsewhere, find, lands, read, shown, undoing, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(name: string, w: World, params: object = {}, options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount(name, params as never)
  await host.tick(700)
}
const theirs = async (w: World, fn: string, payload: Json) => {
  const answer = await elsewhere(host, w, fn, payload)
  await host.tick(600)
  return answer
}

/** The gaps of the sentence that says how it is told, as they are filled. */
const gaps = () =>
  (host.prop('told', 'parts') as (string | { text: string })[]).flatMap((p) =>
    typeof p === 'string' ? [] : [p.text.replaceAll('\u00a0', ' ')],
  )

describe('which one the new words replace', () => {
  const text = 'Mira owns billing now. Ask her about invoices.'
  const chosen = () => host.prop('keep', 'selected')

  it('the one chosen, whatever comes meanwhile; with other words typed, the closest of then is on the card', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text })
    expect(read(host, 'knows')[1]).toBe('Leo owns billing. Ask him about invoices.')
    await host.select('keep', 1)
    await theirs(w, 'memory::save', { bank: SHOP, text: 'Mira owns billing and invoices. Ask her.' })
    expect(read(host, 'knows')[1]).toBe('Leo owns billing. Ask him about invoices.')
    expect(chosen()).toBe(1)
    await host.type('text', `${text} Always.`)
    await host.tick(400)
    expect(read(host, 'knows')[1]).toBe('Mira owns billing and invoices. Ask her.')
    expect(chosen()).toBe(0)
    await host.press('remember')
    expect(called(host, 'memory::supersede')).toEqual([])
    expect(find(w, SHOP, 's5').invalid_at).toBeUndefined()
  })

  it('it is chosen again when it says something else', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text })
    await host.select('keep', 1)
    // More words of the same: the choice stands.
    await host.type('text', `${text} Not Leo.`)
    await host.tick(400)
    expect(chosen()).toBe(1)
    await theirs(w, 'memory::update', {
      bank: SHOP,
      id: 's5',
      text: 'Leo owns billing. Ask him about invoices, not Mira.',
    })
    expect(chosen()).toBe(0)
    expect(read(host, 'knows')).toContain('It says something else now. Choose again.')
    // A tap that was on its way is of the choice that was there.
    await lands(host, 'remember')
    expect(called(host, 'memory::save')).toEqual([])
    await host.tick(600)
    await host.select('keep', 1)
    expect(read(host, 'knows')).not.toContain('It says something else now. Choose again.')
    await host.press('remember')
    expect(called(host, 'memory::supersede')).toHaveLength(1)
    expect(find(w, SHOP, 's5').superseded_by).toBeDefined()
  })

  it('the choice stands when only how often it was said, its label or its pin changes', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text })
    await host.select('keep', 1)
    for (const change of [{ again: true }, { week: true }, { pinned: true }]) {
      await theirs(w, 'memory::update', { bank: SHOP, id: 's5', ...change })
      expect([change, chosen()]).toEqual([change, 1])
    }
    await host.press('remember')
    // Told in every chat by now, it can't point to the new one: it is forgotten.
    expect(find(w, SHOP, 's5').invalid_at).toBeDefined()
    expect(shown(host, 'both')).toBe(false)
  })

  it('it is forgotten meanwhile: the card says so when it shows another', async () => {
    const w = world()
    w.records[SHOP].push(memoryOf('z9', 'Mira owns billing questions.'))
    await page('new', w, { bank: SHOP, text })
    await host.select('keep', 1)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's5' })
    expect(read(host, 'knows')[1]).toBe('Mira owns billing questions.')
    expect(chosen()).toBe(0)
    expect(read(host, 'knows')).toContain('The one you chose is not told any more. This is another.')
  })

  it('when it could not be replaced, both are told, and it can be tried again', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text })
    await host.select('keep', 1)
    // Changed as the person taps, before anybody is told.
    answersOf(w)['memory::update']({ bank: SHOP, id: 's5', text: 'Leo owns billing until January.' } as never, host)
    await host.press('remember')
    await host.tick(400)
    expect(read(host, 'both')).toEqual([
      'IT IS STILL TOLD TOO',
      'Leo owns billing until January.',
      'It could not be replaced.',
      'Replace it now',
    ])
    expect(shown(host, 'replaced')).toBe(false)
    await host.press('replace')
    expect(shown(host, 'both')).toBe(false)
    expect(read(host, 'saved')).toContain('It will remember')
    expect(find(w, SHOP, 's5').invalid_at).toBeDefined()
    expect(host.prop('replaced', 'before')).toEqual(['Leo owns billing until January.'])
    await host.press('undo')
    expect(find(w, SHOP, 's5').invalid_at).toBeUndefined()
  })
})

describe('words that somebody else changes too', () => {
  const start = async (w: World) => {
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', 'Releases leave on Thursdays.')
  }

  it('theirs are not written over unless the person says so', async () => {
    const w = world()
    await start(w)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Fridays, and Mira signs them.' })
    expect(read(host, 'meanwhile')).toEqual([
      'IT CHANGED WHILE YOU WROTE',
      'Releases leave on Fridays, and Mira signs them.',
      'Keep mine',
      'Take these',
    ])
    expect(host.prop('save', 'enabled')).toBe(false)
    await host.press('mine')
    expect(shown(host, 'meanwhile')).toBe(false)
    await host.press('save')
    expect(read(host, 'words')).toEqual(['Releases leave on Thursdays.'])
  })

  it('or takes theirs, to go on from them', async () => {
    const w = world()
    await start(w)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Fridays, and Mira signs them.' })
    await host.press('theirs')
    expect(host.prop('draft', 'value')).toBe('Releases leave on Fridays, and Mira signs them.')
    expect(host.prop('save', 'enabled')).toBe(false)
  })

  it('a pin or a count that changes is no reason to stop', async () => {
    const w = world()
    await start(w)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', again: true })
    expect(shown(host, 'meanwhile')).toBe(false)
    await host.press('save')
    expect(read(host, 'words')).toEqual(['Releases leave on Thursdays.'])
  })

  it('forgotten meanwhile, there is nothing to change', async () => {
    const w = world()
    await start(w)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    expect(read(host, 'meanwhile')).toEqual([
      'IT WAS FORGOTTEN WHILE YOU WROTE',
      'Your words stay here, to read and copy.',
    ])
    expect(host.prop('save', 'enabled')).toBe(false)
  })

  it('in a row of the book too', async () => {
    const w = world()
    await page('root', w)
    await host.press(`place:${SHOP}`)
    const row = `row:${SHOP}/s7`
    if (!shown(host, row)) await host.press('more')
    await host.press(`text:${SHOP}/s7`)
    await host.press(`change:${SHOP}/s7`)
    await host.type('draft', 'Releases leave on Thursdays.')
    await theirs(w, 'memory::update', { bank: SHOP, id: 's7', text: 'Releases leave on Mondays.' })
    expect(read(host, 'meanwhile')).toContain('Releases leave on Mondays.')
    expect(host.prop('save', 'enabled')).toBe(false)
  })
})

describe('an agent’s note', () => {
  const MINE = 'An agent wrote it down first. You made it yours.'

  it('confirmed, it is the person’s; taken back, it is a note again', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's3' })
    expect(read(host, 'without')).toEqual(['Nobody said it. An agent wrote it down while it worked.'])
    await host.press('right')
    expect(host.toasts[0]).toMatchObject({ text: 'Good. It counts as said by you.' })
    expect(read(host, 'without')).toEqual([MINE])
    expect(read(host, 'meta')).toEqual(['Said once, just now'])
    // It says when it was learnt, not when it was confirmed.
    expect(read(host, 'from')[1]).toBe('Today 13:40')
    const [, back] = [host.dispose(), world()]
    await page('memory', back, { bank: SHOP, id: 's3' }, { ui: undoing } as never)
    await host.press('right')
    await host.tick(400)
    expect(read(host, 'without')).toEqual(['Nobody said it. An agent wrote it down while it worked.'])
  })

  it('reworded, it is the person’s', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's3' })
    await host.press('change')
    await host.type('draft', 'The warehouse portal has no API. Ask Leo.')
    await host.press('save')
    expect(read(host, 'words')).toEqual(['The warehouse portal has no API. Ask Leo.'])
    expect(read(host, 'without')).toEqual([MINE])
  })
})

describe('words it knows already', () => {
  const FAIR = 'Mira is at the trade fair until Monday.'

  it('are told as they were, and that is what the page shows', async () => {
    const w = world()
    Object.assign(find(w, YOU, 'y10'), { pinned: true })
    await page('new', w, { text: 'ana is allergic  to peanuts.' })
    expect(read(host, 'knows')).toEqual([
      'IT ALREADY KNOWS',
      'Ana is allergic to peanuts.',
      'You · Said once, 21 Nov · in every chat',
      'These very words: it counts as said once more.',
    ])
    expect(gaps()).toEqual(['in every chat', 'any repository'])
    await host.press('remember')
    // Nothing was chosen, so nothing but the count is asked for.
    expect(called(host, 'memory::save')).toEqual([])
    expect(called(host, 'memory::update')).toEqual([
      { bank: YOU, id: 'y10', expected_memory: { revision: 1 }, again: true },
    ])
    expect(find(w, YOU, 'y10')).toMatchObject({ pinned: true, corroboration: 1 })
    expect(read(host, 'saved')).toEqual([
      'It knew that. It counts as said again',
      'Ana is allergic to peanuts.',
      'Told in every chat in any repository',
    ])
  })

  it('for a week, now until the person says otherwise', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text: FAIR })
    expect(gaps()).toEqual(['when it comes up', 'acme/shop', 'Friday 25'])
    await host.select('told', 'end')
    await host.press('pick:I say otherwise')
    await host.press('remember')
    expect(called(host, 'memory::update')[0]).toMatchObject({ again: true, week: false })
    expect(called(host, 'memory::update')[0]).not.toHaveProperty('pinned')
    expect(find(w, SHOP, 's22').tags).toEqual([])
    expect(read(host, 'saved').at(-1)).toBe('Told when it comes up in acme/shop')
    await host.press('undo')
    expect(find(w, SHOP, 's22')).toMatchObject({ tags: ['transient'], corroboration: 0 })
  })

  it('a pin set elsewhere a moment before is not lost, seen or not', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text: FAIR })
    await theirs(w, 'memory::update', { bank: SHOP, id: 's22', pinned: true })
    expect(gaps()).toEqual(['in every chat', 'acme/shop'])
    // And once more, as the person taps, before anybody is told.
    answersOf(w)['memory::update']({ bank: SHOP, id: 's22', again: true } as never, host)
    await host.press('remember')
    expect(shown(host, 'saved')).toBe(false)
    expect(host.toasts.at(-1)).toMatchObject({ text: 'It changed meanwhile. This is what it says now.' })
    await host.tick(400)
    await host.press('remember')
    expect(find(w, SHOP, 's22')).toMatchObject({ pinned: true, corroboration: 2 })
  })

  it('in another place, they are something new there', async () => {
    const w = world()
    await page('new', w, { bank: SITE, text: FAIR })
    expect(gaps()[0]).toBe('when it comes up')
    expect(shown(host, 'keep')).toBe(true)
    await host.press('remember')
    expect(called(host, 'memory::save')[0]).toMatchObject({ bank: SITE, tags: [] })
  })

  it('forgotten once, they come back told as the page says, in one step back', async () => {
    const w = world()
    const x5 = find(w, SHOP, 'x5')
    Object.assign(x5, { pinned: true, tags: ['transient'] })
    w.revisions[`${SHOP}/x5@2`] = { ...x5 }
    await page('new', w, { bank: SHOP, text: 'Leo is away until 11 December.' })
    expect(gaps()[0]).toBe('when it comes up')
    await host.press('remember')
    expect(find(w, SHOP, 'x5')).toMatchObject({ pinned: false, tags: [] })
    expect(read(host, 'saved').at(-1)).toBe('Told when it comes up in acme/shop')
    await host.press('undo')
    expect(find(w, SHOP, 'x5').invalid_at).toBeDefined()
  })
})

describe('what is saved is what was asked', () => {
  it('for a week, it says until when', async () => {
    const w = world()
    await page('new', w, { bank: SHOP, text: 'The dock closes at noon.' })
    await host.select('told', 'end')
    await host.press('pick:A week from now')
    await host.press('remember')
    expect(read(host, 'saved').at(-1)).toBe('Told when it comes up in acme/shop, until 25 Dec')
  })
})

describe('how long a sentence can be', () => {
  // 1,499 letters, and 2,098 bytes: the worker counts bytes.
  const long = `${'ação '.repeat(299)}ação`

  it('is counted as the worker does', async () => {
    const w = world()
    await page('new', w, { bank: SHOP })
    await host.type('text', long)
    expect(host.prop('remember', 'enabled')).toBe(false)
    expect(host.prop('text', 'error')).toBe('That is a page. Say it in a sentence or two.')
    await host.type('text', 'ação '.repeat(200))
    expect(host.prop('remember', 'enabled')).toBe(true)
  })

  it('and in a change of words', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.press('change')
    await host.type('draft', long)
    expect(host.prop('save', 'enabled')).toBe(false)
    expect(host.prop('draft', 'error')).toBe('That is a page. Say it in a sentence or two.')
  })
})

describe('what ended with its ticket', () => {
  it('is in what runs out, with why, and saying it again is not offered', async () => {
    const w = world({ closed: new Set(['#482']) })
    await page('ending', w, { bank: SHOP, id: 's6' })
    expect(read(host, 'fate').slice(0, 2)).toEqual([
      'Release 2.4 waits for #482.',
      'Its ticket was closed, so no chat is told it any more.',
    ])
    expect(host.prop('still', 'visible')).toBe(false)
    await host.press('without-number')
    expect(host.deck.at(-1)).toMatchObject({ name: 'memory', params: { bank: SHOP, id: 's6', edit: true } })
    expect(host.prop('draft', 'value')).toBe('Release 2.4 waits for #482.')
  })

  it('but not one of long ago', async () => {
    const w = world({ closed: new Set(['K-7']) })
    const at = NOW - 40 * 86_400_000
    w.records[SHOP].push(memoryOf('k7', 'K-7 waits for paint.', { created_at: at, updated_at: at, stated_at: at }))
    await page('ending', w)
    const lanes = (host.prop('lanes', 'tracks') as { id: string }[]).map((t) => t.id)
    expect(lanes).not.toContain(`${SHOP}/k7`)
  })
})

describe('a place that was deleted meanwhile', () => {
  it('gets nothing, and says so', async () => {
    const w = world()
    await page('memory', w, { bank: SHOP, id: 's7' })
    await host.select('told', 'where')
    w.trashed.add(SITE)
    await host.press('pick:acme/site')
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Couldn’t move it: that place was deleted.' })
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
    expect(find(w, YOU, 'y1')).toBeDefined()
  })
})
