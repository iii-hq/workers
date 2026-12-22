/** Where its text goes: what is wrong with it over the first page, who gets it, and the yes before any of it leaves. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, NOW, YOU } from './data'
import { answersOf, app, called, elsewhere, gate, HELD, OFF, read, ready, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function book(w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('root')
}
const goes = (w: World, learning: World['goes']['learning'][0], meaning: World['goes']['meaning'][0]) => {
  w.goes = { learning: [learning, HELD], meaning: [meaning, HELD] }
  return w
}
const LOCAL = ready('minilm', 'minilm', 'local', 'sentence-transformers/all-MiniLM-L6-v2@e4ce9877')
const wide = { env: { windowClass: 'wide', width: 1440 } } as const
const asks = () => called(host, 'memory::providers')

describe('what is wrong with it, over the first page', () => {
  it('nothing, while both have a model', async () => {
    await book()
    expect(shown(host, 'amiss')).toBe(false)
    expect(read(host, 'goings')).toEqual([
      'WHERE ITS TEXT GOES',
      'To Anthropic and OpenAI',
      'To learn from chats, and to compare by meaning',
    ])
  })

  it('a new install, with no model of its own: chats teach it nothing, and what to do', async () => {
    await book(world({ only: true }))
    expect(read(host, 'amiss')).toEqual([
      'New chats teach it nothing',
      'Memories come up by their words alone too. Add a model it can use on the engine’s computer, or allow others.',
    ])
    expect(read(host, 'goes')[0]).toBe('To no model')
    await host.press('amiss')
    expect(host.prop('where', 'open')).toBe(true)
  })

  it('in a wide window too, and the way there is beside the rules', async () => {
    await book(world({ only: true }), wide)
    expect(read(host, 'amiss')[0]).toMatch(/^New chats teach it nothing/)
    await host.press('goes')
    expect(host.prop('where', 'open')).toBe(true)
  })

  it('an empty one does not say it learns as you chat', async () => {
    const empty = { banks: [{ name: YOU, description: '' }], records: { [YOU]: [] }, rules: {} }
    await book(world({ ...empty, only: true }))
    expect(read(host, 'empty')[1]).toBe('It is not learning from chats now. You can tell it something here.')
    expect([shown(host, 'amiss'), shown(host, 'goings')]).toEqual([true, false])
    host.dispose()
    await book(world(empty))
    expect(read(host, 'empty')[1]).toMatch(/^As you chat, it keeps/)
    // And who gets it, before there is anything to get.
    expect(read(host, 'goes')[0]).toBe('To Anthropic and OpenAI')
  })

  it('one of the two alone, in the worker’s words', async () => {
    const down = {
      state: 'unavailable',
      locality: 'unknown',
      detail: 'waiting for ollama, which is down or restarting',
    }
    await book(goes(world(), down, LOCAL))
    expect(read(host, 'amiss').slice(0, 2)).toEqual([
      'New chats teach it nothing',
      'Waiting for ollama, which is down or restarting.',
    ])
    host.dispose()
    const spent = { ...ready('openai', 'OpenAI', 'remote'), last_error: '429 insufficient_quota' }
    await book(goes(world(), LOCAL, spent))
    expect(read(host, 'amiss').slice(0, 2)).toEqual([
      'Memories come up by their words alone',
      '429 insufficient_quota.',
    ])
    host.dispose()
    await book(goes(world(), spent, LOCAL))
    expect(read(host, 'amiss')[0]).toBe('It could not learn from the last chat')
  })

  it('turned off by the person, it is no fault', async () => {
    await book(goes(world({ learns: false }), OFF, OFF))
    expect(shown(host, 'amiss')).toBe(false)
    expect(read(host, 'goes')[0]).toBe('To no model')
    await host.press('goes')
    expect(read(host, 'learning')).toEqual([
      'New chats, with the memories and rules near them, to learn from',
      'Nobody. It is set not to learn from chats.',
    ])
  })

  it('a worker that does not tell, or answers something else: nothing is said', async () => {
    await book(world({ only: true, missing: new Set(['memory::providers']) }))
    expect([shown(host, 'amiss'), shown(host, 'goings')]).toEqual([false, false])
    expect(read(host, 'today')[0]).toBe('5 new today')
    host.dispose()
    await book(world({ only: true, broken: { 'memory::providers': new HostError('timeout', 'x') } }))
    expect([shown(host, 'amiss'), shown(host, 'goings')]).toEqual([false, false])
    host.dispose()
    await book(goes(world(), {}, LOCAL))
    expect([shown(host, 'amiss'), shown(host, 'goings')]).toEqual([false, false])
  })
})

describe('who gets it', () => {
  it('names each, its model, and whether it leaves', async () => {
    const mystery = { ...ready('custom', 'Custom', 'unknown'), backfill_error: 'bank main: 429' }
    await book(goes(world(), LOCAL, mystery))
    expect(read(host, 'goes')[0]).toBe('To Custom')
    await host.press('goes')
    expect(read(host, 'learning')).toEqual([
      'New chats, with the memories and rules near them, to learn from',
      'minilm, all-MiniLM-L6-v2',
      'On the engine’s computer',
    ])
    expect(read(host, 'meaning')).toEqual([
      'Every memory, and what chats ask, to compare by meaning',
      'Custom',
      'It does not say where it runs, so take it as leaving',
      'Some memories still wait for it: bank main: 429.',
    ])
  })

  it('all of it there: it stays', async () => {
    await book(goes(world(), LOCAL, LOCAL))
    expect(read(host, 'goes')[0]).toBe('It stays on the engine’s computer')
  })
})

describe('only on the engine’s computer', () => {
  const set = () => called(host, 'memory::local-only')

  it('says whom it would go to, and nothing leaves before the yes', async () => {
    const w = world({ only: true })
    await book(w)
    await host.press('goes')
    const to =
      'ew chats, with the memories and rules near them, go to Anthropic, to learn from. Every memory, and what chats ask, goes to OpenAI, to compare by meaning.'
    expect(read(host, 'only')).toEqual(['Only on the engine’s computer', `Turn it off, and n${to}`])
    expect(asks()).toEqual([{}, { local_only: false }])
    await host.toggle('only-switch')
    expect(read(host, 'only')).toEqual([
      'Only on the engine’s computer',
      'Let its text leave the engine’s computer?',
      `N${to}`,
      'Let it leave',
      'Keep it there',
    ])
    expect([set(), w.only]).toEqual([[], true])
    await host.press('keep')
    expect([host.prop('only-switch', 'checked'), shown(host, 'only-ask') && host.prop('only-ask', 'visible')]).toEqual([
      true,
      false,
    ])
    // Closed with the question open, it is not asked when it opens again.
    await host.toggle('only-switch')
    await host.emit('where', 'dismiss')
    await host.press('goes')
    expect(host.prop('only-ask', 'visible')).toBe(false)

    await host.toggle('only-switch')
    await host.press('let-go')
    await host.settle()
    expect(set()).toEqual([{ on: false }])
    await host.tick(200)
    expect(host.prop('only-switch', 'checked')).toBe(false)
    expect(shown(host, 'amiss')).toBe(false)
    expect(read(host, 'learning')[1]).toBe('Anthropic, claude-haiku')

    // Back on asks nothing: it only keeps.
    await host.toggle('only-switch')
    await host.settle()
    expect([set().at(-1), w.only, host.prop('only-switch', 'checked')]).toEqual([{ on: true }, true, true])
  })

  it('one that does not know whom it would go to does not let it go', async () => {
    const w = world({ only: true })
    await book(w)
    w.broken = { 'memory::providers': new HostError('timeout', 'x') }
    await host.press('goes')
    expect(host.prop('only-switch', 'enabled')).toBe(false)
    expect(read(host, 'only').at(-1)).toBe('Couldn’t ask whom it would go to with this off, so it stays on.')
  })

  it('nobody would get it as things are: says that it may be anybody', async () => {
    const w = world({ only: true })
    w.goes.learning[0] = w.goes.meaning[0] = { state: 'unavailable', locality: 'unknown', detail: 'none' }
    await book(w)
    await host.press('goes')
    expect(read(host, 'only').at(-1)).toMatch(/from then on any provider this engine has may get it\.$/)
  })

  it('turned somewhere else, the page follows', async () => {
    const w = world()
    await book(w)
    expect(shown(host, 'amiss')).toBe(false)
    await elsewhere(host, w, 'memory::local-only', { on: true })
    await host.tick(200)
    expect(shown(host, 'amiss')).toBe(true)
  })

  it('a worker that tells and can’t turn it: no switch', async () => {
    const w = world({ only: true })
    const { embedding: _, ...before } = answersOf(w)['memory::bank::list']({}, { clock: NOW }) as Json
    await book(w, { calls: { 'memory::bank::list': () => before as never } })
    await host.press('amiss')
    expect(read(host, 'learning')[1]).toBe('No model does it now.')
    expect(host.prop('only', 'visible')).toBe(false)
  })

  it('an answer from before it was turned does not come over the one of now', async () => {
    const w = world()
    const first = gate()
    let n = 0
    w.wait = (fn) => (fn === 'memory::providers' && n++ === 0 ? first.hold : undefined)
    await book(w)
    await elsewhere(host, w, 'memory::local-only', { on: true })
    await host.tick(200)
    expect(shown(host, 'amiss')).toBe(true)
    first.open()
    await host.tick(200)
    expect(shown(host, 'amiss')).toBe(true)
  })

  it('a refusal says so, and it stays as it was', async () => {
    const w = world({
      broken: {
        'memory::local-only': new HostError('invocation_failed', 'sibling_unavailable: configuration::set: refused'),
      },
    })
    await book(w)
    await host.press('goes')
    await host.toggle('only-switch')
    await host.settle()
    expect(read(host, 'only').at(-1)).toBe('Couldn’t turn it on: configuration::set: refused')
    expect(host.prop('only-switch', 'checked')).toBe(false)
  })
})

describe('what a chat would be told', () => {
  it('by words alone, and why', async () => {
    host = await app(world({ only: true }))
    await host.mount('root')
    await host.press('ask')
    await host.tick(400)
    expect(read(host, 'how')).toEqual([
      'By words alone: it may use only models on the engine’s computer, and none there compares meanings.',
    ])
    await host.type('question', 'Who owns billing invoices?')
    await host.tick(400)
    // Nobody to ask by meaning: no button that would do nothing.
    expect(read(host, 'how').length).toBe(1)
  })
})
