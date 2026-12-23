/** Where its text goes: what is wrong with it over the first page, who gets it, and the yes before any of it leaves. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { type Json, NOW, YOU } from './data'
import {
  answersOf,
  app,
  called,
  elsewhere,
  gate,
  HELD,
  OFF,
  read,
  ready,
  shown,
  UNTOLD,
  type World,
  world,
} from './fake'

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
/** A worker that has no way to turn it, and may not tell either. */
const before = (w: World): Parameters<typeof app>[1] => {
  const { embedding: _, ...banks } = answersOf(w)['memory::bank::list']({}, { clock: NOW }) as Json
  return { calls: { 'memory::bank::list': () => banks as never } }
}
const goes = (w: World, learning: World['goes']['learning'][0], meaning: World['goes']['meaning'][0]) => {
  w.goes = { learning: [learning, HELD], meaning: [meaning, HELD] }
  return w
}
const LOCAL = ready('minilm', 'minilm', 'local', 'sentence-transformers/all-MiniLM-L6-v2@e4ce9877')
const DOWN = {
  state: 'unavailable',
  locality: 'unknown',
  detail: 'waiting for ollama, which is down or restarting',
}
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
      'Memories come up by their words alone too. No provider that runs on this machine is registered. No embedding provider runs on this machine.',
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
    expect(read(host, 'empty')[1]).toBe('It is not learning from new chats now. You can tell it something here.')
    expect([shown(host, 'amiss'), shown(host, 'goings')]).toEqual([true, false])
    host.dispose()
    await book(goes(world(empty), DOWN, LOCAL))
    expect(read(host, 'empty')[1]).toBe('It is not learning from new chats now. You can tell it something here.')
    host.dispose()
    await book(world({ ...empty, broken: { 'memory::providers': new HostError('timeout', 'x') } }))
    expect(read(host, 'empty')[1]).toMatch(/^It can’t tell whether it learns/)
    expect(read(host, 'goes')[0]).toBe('It can’t tell now')
    host.dispose()
    await book(world(empty))
    expect(read(host, 'empty')[1]).toMatch(/^As you chat, it keeps/)
    // And who gets it, before there is anything to get.
    expect(read(host, 'goes')[0]).toBe('To Anthropic and OpenAI')
  })

  it('one of the two alone, in the worker’s words', async () => {
    // One that is down gets those chats once it is back; one that may not be asked, never.
    await book(goes(world(), DOWN, LOCAL))
    expect(read(host, 'amiss').slice(0, 2)).toEqual([
      'It is not learning from new chats now',
      'Waiting for ollama, which is down or restarting.',
    ])
    await host.press('amiss')
    const back =
      'A chat that ends meanwhile is learnt from with its next message, or once its message is put back in the Queue.'
    expect(read(host, 'learning').at(-1)).toBe(back)
    expect(read(host, 'meaning')).not.toContain(back)
    host.dispose()
    const pinned = {
      ...HELD,
      detail:
        'local-only mode blocks the extraction model openai::gpt-5: OpenAI is a remote provider; choose a model that runs on this machine',
    }
    const w = world({ only: true })
    w.goes = { learning: [OFF, pinned], meaning: [OFF, LOCAL] }
    await book(w)
    expect(read(host, 'amiss').slice(0, 2)).toEqual([
      'New chats teach it nothing',
      'Local-only mode blocks the extraction model openai::gpt-5: OpenAI is a remote provider; choose a model that runs on this machine.',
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

  it('a worker of before, that does not tell: nothing is said', async () => {
    const w = world({ only: true, missing: new Set(['memory::providers']) })
    await book(w, before(w))
    expect([shown(host, 'amiss'), shown(host, 'goings')]).toEqual([false, false])
    expect(read(host, 'today')[0]).toBe('5 new today')
  })

  it('an answer that does not come, or says something else: it can’t tell, and says that', async () => {
    const failing = world({ only: true, broken: { 'memory::providers': new HostError('timeout', 'x') } })
    const absent = world({ only: true, missing: new Set(['memory::providers']) })
    for (const w of [failing, absent, goes(world(), {}, LOCAL)]) {
      await book(w)
      expect(shown(host, 'amiss')).toBe(false)
      expect(read(host, 'goes')).toEqual(['It can’t tell now', 'Take it as leaving the engine’s computer'])
      await host.press('goes')
      expect(host.prop('where', 'open')).toBe(true)
      expect(read(host, 'untold')[0]).toBe(
        'It can’t tell now who gets its text, so take it as leaving the engine’s computer.',
      )
      expect(shown(host, 'only-switch')).toBe(false)
      host.dispose()
    }
    await book()
  })
})

describe('it is read again', () => {
  const HOLDS = 'To models on the engine’s computer, for now'
  const moved = (w: World) => goes(w, ready('openai', 'OpenAI', 'remote', 'openai::gpt-5'), LOCAL)

  it('every half a minute, while a page is on screen', async () => {
    const w = goes(world(), LOCAL, LOCAL)
    await book(w)
    expect(read(host, 'goes')[0]).toBe(HOLDS)
    moved(w)
    await host.tick(31_000)
    expect(read(host, 'goes')[0]).toBe('To OpenAI')
    // A warning goes by itself too.
    goes(w, DOWN, LOCAL)
    await host.tick(31_000)
    expect(shown(host, 'amiss')).toBe(true)
    goes(w, LOCAL, LOCAL)
    await host.tick(31_000)
    expect(shown(host, 'amiss')).toBe(false)
    const n = asks().length
    await host.env({ visible: false })
    await host.tick(120_000)
    expect(asks().length).toBe(n)
  })

  it('when the sheet opens, and while it is open without taking the question away', async () => {
    const w = goes(world(), LOCAL, LOCAL)
    await book(w)
    moved(w)
    await host.press('goes')
    expect(read(host, 'learning').slice(1)).toEqual(['OpenAI, gpt-5', 'It leaves the engine’s computer'])
    host.dispose()

    const held = world({ only: true })
    await book(held)
    await host.press('goes')
    await host.toggle('only-switch')
    expect(read(host, 'only')[2]).toContain('go to Anthropic')
    held.goes.learning[0] = ready('openai', 'OpenAI', 'remote')
    await host.tick(31_000)
    expect(host.prop('only-ask', 'visible')).toBe(true)
    expect(read(host, 'only')[2]).toContain('go to OpenAI')
  })

  it('when the person is back from another page', async () => {
    const w = goes(world(), LOCAL, LOCAL)
    await book(w)
    await host.press('today')
    moved(w)
    await host.back()
    await host.settle()
    expect(read(host, 'goes')[0]).toBe('To OpenAI')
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

  it('its line says what it goes for, and only of what goes there', async () => {
    const REMOTE = ready('custom', 'Custom', 'remote')
    const [learn, compare] = ['To learn from chats', 'To compare by meaning']
    const there = 'To models on the engine’s computer, for now'
    for (const [learning, meaning, to, more] of [
      [LOCAL, OFF, there, learn],
      [OFF, LOCAL, there, compare],
      [REMOTE, OFF, 'To Custom', learn],
      [OFF, OFF, 'To no model', 'It is set to use none'],
      // The other one stays there, or nobody does it now.
      [LOCAL, REMOTE, 'To Custom', compare],
      [LOCAL, DOWN, there, learn],
      [DOWN, OFF, 'To no model, for now', learn],
      [LOCAL, LOCAL, there, 'To learn from chats, and to compare by meaning'],
    ] as const) {
      await book(goes(world(), learning, meaning))
      expect(read(host, 'goes')).toEqual([to, more])
      host.dispose()
    }
    await book()
  })

  it('models there, for as long as it may use no other', async () => {
    await book(goes(world(), LOCAL, LOCAL))
    expect(read(host, 'goes')[0]).toBe('To models on the engine’s computer, for now')
    host.dispose()
    const w = world({ only: true })
    w.goes = { learning: [LOCAL, LOCAL], meaning: [LOCAL, LOCAL] }
    await book(w)
    expect(read(host, 'goes')[0]).toBe('To models on the engine’s computer')
    host.dispose()
    await book(goes(world(), DOWN, DOWN))
    expect(read(host, 'goes')[0]).toBe('To no model, for now')
    await host.press('goes')
    // Of chats alone: a memory waits for nobody to put it back.
    expect(read(host, 'learning').at(-1)).toMatch(/^A chat that ends meanwhile/)
    expect(read(host, 'meaning').at(-1)).toBe('Waiting for ollama, which is down or restarting.')
  })

  it('the router does not say who: it leaves, and is no fault', async () => {
    const old = 'llm-router does not say which providers embed; start or update it'
    await book(goes(world(), { ...UNTOLD, provider: 'openai', model: 'openai::gpt-5' }, { ...UNTOLD, detail: old }))
    expect(shown(host, 'amiss')).toBe(false)
    expect(read(host, 'goes')[0]).toBe('To openai and a provider it can’t name')
    await host.press('goes')
    expect(read(host, 'learning').slice(1)).toEqual([
      'openai, gpt-5',
      'It can’t tell where that runs, so take it as leaving',
      'router::embed::providers: invocation timed out.',
    ])
    expect(read(host, 'meaning').slice(1)).toEqual([
      'A provider it can’t name',
      'It can’t tell where that runs, so take it as leaving',
      `${old}.`,
    ])
  })

  it('one that is down and takes it back is named', async () => {
    await book(goes(world(), { ...LOCAL, waiting: ['Anthropic', 'OpenAI'] }, LOCAL))
    await host.press('goes')
    expect(read(host, 'learning').at(-1)).toBe('Anthropic or OpenAI gets it instead once it answers again.')
  })

  it('memory-consolidate sends memories too, and the switch does not cover it', async () => {
    const local = (state?: string) => {
      const w = world({ only: true, others: state ? [{ worker: 'memory-consolidate', state }] : [] })
      w.goes = { learning: [LOCAL, LOCAL], meaning: [LOCAL, LOCAL] }
      return w
    }
    await book(local('connected'))
    expect(read(host, 'goes')).toEqual([
      'To models on the engine’s computer',
      'And memory-consolidate can send memories to another',
    ])
    await host.press('goes')
    expect(read(host, 'others')).toEqual([
      'memory-consolidate runs on this engine too. It can send memories to the model in its own settings, wherever that is, and this switch does not cover it.',
    ])
    host.dispose()
    await book(local('unknown'))
    expect(read(host, 'goes')[1]).toBe('It can’t tell if memory-consolidate sends them on')
    await host.press('goes')
    expect(read(host, 'others')[0]).toMatch(/^It can’t tell whether memory-consolidate runs on this engine\./)
    host.dispose()
    await book(local())
    expect(read(host, 'goes')[1]).toBe('To learn from chats, and to compare by meaning')
    await host.press('goes')
    expect(shown(host, 'others')).toBe(false)
  })
})

describe('only on the engine’s computer', () => {
  const set = () => called(host, 'memory::local-only')

  it('says whom it would go to, and nothing leaves before the yes', async () => {
    const w = world({ only: true })
    await book(w)
    await host.press('goes')
    const to =
      'ew chats, and any still waiting, with the memories and rules near them, go to Anthropic, to learn from. Every memory, and what chats ask, goes to OpenAI, to compare by meaning.'
    expect(read(host, 'only')).toEqual(['Only on the engine’s computer', `Turn it off, and n${to}`])
    // As it is, and as it would be: a draft, which sets nothing.
    expect([...new Set(asks().map((p) => JSON.stringify(p)))]).toEqual(['{}', '{"local_only":false}'])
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
    w.wait = (fn, p) =>
      fn === 'memory::providers' && p.local_only === false ? Promise.reject(new HostError('timeout', 'x')) : undefined
    await host.press('goes')
    expect(host.prop('only-switch', 'enabled')).toBe(false)
    expect(read(host, 'only').at(-1)).toBe('Couldn’t ask whom it would go to with this off, so it stays on.')
  })

  it('names who gets it once back, and those who can’t be named', async () => {
    const w = world({ only: true })
    const line = async (learning: Json, meaning: Json) => {
      w.goes.learning[0] = learning
      w.goes.meaning[0] = meaning
      await book(w)
      await host.press('goes')
      const said = read(host, 'only').at(-1)
      host.dispose()
      return said
    }
    const down = (...waiting: string[]) => ({ ...DOWN, waiting })
    const chats = 'Turn it off, and new chats, and any still waiting, with the memories and rules near them, go to'
    const all = 'Every memory, and what chats ask, goes to'
    expect(await line(down('Anthropic'), w.goes.meaning[0])).toBe(
      `${chats} Anthropic once it answers again, to learn from. ${all} OpenAI, to compare by meaning.`,
    )
    const later =
      'stay on the engine’s computer as things are, but from then on any provider this engine has may get them.'
    expect(await line({ ...LOCAL, waiting: ['Anthropic', 'Gemini'] }, down())).toBe(
      `${chats} Anthropic or Gemini once it answers again, to learn from. ${all} the first provider that can do it, to compare by meaning. New chats ${later}`,
    )
    expect(await line({ ...ready('custom', 'Custom', 'remote'), waiting: ['Anthropic'] }, UNTOLD)).toBe(
      `${chats} Custom, or Anthropic once it answers again, to learn from. ${all} a provider it can’t name, to compare by meaning.`,
    )
    // One of the two there today, which another may do tomorrow.
    expect(await line(ready('anthropic', 'Anthropic', 'remote'), LOCAL)).toBe(
      `${chats} Anthropic, to learn from. Memories, and what chats ask, ${later}`,
    )
    expect(await line(LOCAL, ready('openai', 'OpenAI', 'remote'))).toBe(
      `Turn it off, and every memory, and what chats ask, goes to OpenAI, to compare by meaning. New chats ${later}`,
    )
    expect(await line(ready('anthropic', 'Anthropic', 'remote'), OFF)).toBe(`${chats} Anthropic, to learn from.`)
    expect(await line(LOCAL, OFF)).toBe(
      'Turn it off, and nothing leaves the engine’s computer as things are, but from then on any provider this engine has may get it.',
    )
    await book()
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
    await book(w, before(w))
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
    expect(read(host, 'only-failed')).toEqual(['Couldn’t turn it on: configuration::set: refused'])
    expect(host.prop('only-switch', 'checked')).toBe(false)
  })

  it('a refusal is read, whatever comes of asking again', async () => {
    const w = world({
      broken: { 'memory::local-only': new HostError('invocation_failed', 'sibling_unavailable: refused') },
    })
    await book(w)
    await host.press('goes')
    w.broken['memory::providers'] = new HostError('timeout', 'x')
    await host.toggle('only-switch')
    await host.settle()
    expect(host.prop('where', 'open')).toBe(true)
    expect(read(host, 'only-failed')).toEqual(['Couldn’t turn it on: refused'])
    expect(read(host, 'untold')[0]).toMatch(/^It can’t tell now/)
    // It asks again soon, and the refusal stays until the sheet is closed.
    delete w.broken['memory::providers']
    await host.tick(6_000)
    expect(read(host, 'learning')[1]).toBe('Anthropic, claude-haiku')
    expect(read(host, 'only-failed')).toEqual(['Couldn’t turn it on: refused'])
  })
})

describe('what a chat would be told', () => {
  it('by meaning, through one it can’t name', async () => {
    host = await app(goes(world(), LOCAL, UNTOLD))
    await host.mount('root')
    await host.press('ask')
    await host.tick(400)
    expect(read(host, 'how')[0]).toBe('By words, as you type. By meaning, it goes to a model it can’t name.')
  })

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
