import { describe, expect, test } from 'vitest'
import type { ThingItem, ThingKind } from '../../ui/src/api'
import { message, open, person, talk, type World, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']

const ana = { name: 'ana', display_name: 'Ana' }
const bia = { name: 'bia', display_name: 'Bia Souza' }
const caio = { name: 'caio', display_name: 'Caio Lima' }

async function general(w: World = world(), more: Record<string, (p: any) => unknown> = {}, ui = {}) {
  w.people = [ana, bia, caio].map((p) => person(p))
  w.conversations = w.conversations.map((c) =>
    c.id === 'general' ? talk('general', 'open', 'general', { people: [ana, bia, caio] }) : c,
  )
  const opened = await open(w, ui, more)
  await opened.host.itemPress('conversations', 'general')
  await opened.host.tick(20)
  return { ...opened, w }
}
const tap = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
const type = async (host: Host, tag: string, text: string) => {
  await host.type(tag, text)
  await host.tick(20)
}
const field = (host: Host, tag = 'message') => host.prop(tag, 'value')
const has = (host: Host, tag: string) => host.findAll(tag).length > 0
/** The answers of the question in the field. */
const options = (host: Host) =>
  [0, 1, 2, 3, 4].flatMap((at) => (has(host, `option-text-${at}`) ? [host.prop(`option-text-${at}`, 'value')] : []))
const SAID = '@Bia Souza @Caio Lima when do we go, Thu 15:00, Fri 10:00 or Monday?'
const ASKED = {
  question: 'When do we go?',
  options: ['Thu 15:00', 'Fri 10:00', 'Monday'],
  several: false,
  count: false,
}

describe('a question in the words', () => {
  test('is offered to be pressed, and goes as one with whom it names', async () => {
    const { host, did } = await general()
    await type(host, 'message', 'Are you there?')
    expect(has(host, 'make-it')).toBe(false)
    await type(host, 'message', SAID)
    expect(has(host, 'make-it')).toBe(true)
    await tap(host, 'make-it')
    expect([host.prop('ask-question', 'value'), options(host), field(host), has(host, 'make-it')]).toEqual([
      'When do we go?',
      ASKED.options,
      '@Bia Souza @Caio Lima ',
      false,
    ])
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([{ text: '@Bia Souza @Caio Lima', ask: ASKED }])
    expect([has(host, 'ask'), field(host)]).toEqual([false, ''])
  })

  test('stays words when nobody presses it, and in what is edited it is not offered', async () => {
    const w = world()
    w.messages = [message('c', 3, 'mine', { person: ana })]
    const { host, did } = await general(w)
    await type(host, 'message', 'Thursday or Friday?')
    await tap(host, 'send')
    expect(did('message::send')[0]).not.toHaveProperty('ask')
    await host.itemPress('messages', 'c', { testTag: 'menu' })
    await tap(host, 'menu-edit')
    await type(host, 'message', 'Thursday or Friday?')
    expect(has(host, 'make-it')).toBe(false)
  })
})

describe('a question in the field', () => {
  test('is changed in its words, its answers and how it is answered', async () => {
    const { host, did } = await general()
    await type(host, 'message', SAID)
    await tap(host, 'make-it')
    await type(host, 'ask-question', 'When do we ship?')
    await type(host, 'option-text-1', 'Fri 14:30')
    await tap(host, 'option-out-2')
    expect(options(host)).toEqual(['Thu 15:00', 'Fri 14:30'])
    // Two are the least there can be.
    expect(host.prop('option-out-0', 'visible')).toBe(false)
    await tap(host, 'option-add')
    expect([host.prop('ask-needs', 'text'), host.prop('send', 'enabled')]).toEqual([
      'Each answer needs words of its own.',
      false,
    ])
    await type(host, 'option-text-2', 'Next week')
    await host.select('ask-several', 1)
    await tap(host, 'ask-count')
    await host.tick(20)
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([
      {
        ask: {
          question: 'When do we ship?',
          options: ['Thu 15:00', 'Fri 14:30', 'Next week'],
          several: true,
          count: true,
        },
      },
    ])
  })

  test('is changed by saying it, and by the short ones beside', async () => {
    const { host } = await general()
    await type(host, 'message', 'Thu 15:00 or Fri 10:00?')
    await tap(host, 'make-it')
    await type(host, 'ask-say', 'add Tuesday')
    await host.submit('ask-say')
    await host.tick(20)
    expect([options(host), field(host, 'ask-say')]).toEqual([['Thu 15:00', 'Fri 10:00', 'Tuesday'], ''])
    await tap(host, 'ask Several each')
    expect([host.prop('ask-several', 'selected'), has(host, 'ask Several each')]).toEqual([1, false])
    await host.env({ windowClass: 'wide', platform: 'web', width: 1368, height: 900 })
    await host.tick(20)
    await tap(host, 'ask Add “None of these”')
    expect(options(host)).toEqual(['Thu 15:00', 'Fri 10:00', 'Tuesday', 'None of these'])
    await tap(host, 'ask Ask how many')
    expect(host.prop('ask-count', 'selected')).toBe(true)
  })

  test('is there again after another conversation, and after a message that could not go', async () => {
    const { host, w } = await general()
    await type(host, 'message', SAID)
    await tap(host, 'make-it')
    await host.itemPress('conversations', 'secret')
    await host.tick(20)
    expect(has(host, 'ask')).toBe(false)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(options(host)).toEqual(ASKED.options)
    w.failing['message::send'] = 'You are not in this channel.'
    await tap(host, 'send')
    expect([options(host), field(host)]).toEqual([ASKED.options, '@Bia Souza @Caio Lima'])
    await tap(host, 'ask-out')
    expect([has(host, 'ask'), field(host)]).toEqual([false, SAID])
  })

  test('is there again after the app was closed, and nowhere on the device once it went, nor in another team', async () => {
    const first = await general()
    await type(first.host, 'message', SAID)
    await tap(first.host, 'make-it')
    const kept = Object.fromEntries(first.host.storage)
    const again = async (storage: Record<string, unknown>) => {
      const opened = await open(first.w, {}, {}, storage)
      await opened.host.itemPress('conversations', 'general')
      await opened.host.tick(20)
      return opened.host
    }
    const host = await again(kept)
    expect(options(host)).toEqual(ASKED.options)
    await tap(host, 'send')
    expect([has(host, 'ask'), host.storage.has('added')]).toEqual([false, false])
    const other = await again({ added: { ...(kept.added as object), team: 'team:other' } })
    expect([has(other, 'ask'), other.storage.has('added')]).toEqual([false, false])
  })

  test('gives the words back that it was made of, unless others were written since', async () => {
    const first = await general()
    await type(first.host, 'message', SAID)
    await tap(first.host, 'make-it')
    await first.host.tick(3_000)
    // Also in an app that was closed meanwhile.
    const { host } = await open(first.w, {}, {}, Object.fromEntries(first.host.storage))
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await tap(host, 'ask-out')
    expect([has(host, 'ask'), field(host)]).toEqual([false, SAID])
    await tap(host, 'make-it')
    await type(host, 'message', 'Look at this')
    await tap(host, 'ask-out')
    expect(field(host)).toBe('Look at this')
  })

  test('that is not whole when the files are there holds the message, and is said', async () => {
    let there = (_: unknown) => {}
    const file = () =>
      new Promise((done) => {
        there = done
      })
    const { host, did } = await general(shop(), {
      'thing::search': () => ({ items: [item('shop.png', 'shop.png')], more: false }),
      'thing::file': file,
    })
    await type(host, 'message', SAID)
    await tap(host, 'make-it')
    await tap(host, 'attach')
    await tap(host, 'kind-file')
    await tap(host, 'item-shop.png')
    await tap(host, 'send')
    await type(host, 'option-text-0', '')
    there({ id: 'f1', name: 'shop.png', mime: 'image/png', size: 12 })
    await host.tick(50)
    expect([did('message::send'), has(host, 'ask-needs')]).toEqual([[], true])
    await type(host, 'option-text-0', 'Thu 15:00')
    expect(host.prop('send', 'enabled')).toBe(true)
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([{ files: ['f1'], ask: ASKED }])
  })

  test('can not wait: only words can', async () => {
    const { host } = await general()
    await type(host, 'message', SAID)
    expect(host.prop('wait', 'enabled')).toBe(true)
    await tap(host, 'make-it')
    expect(host.prop('wait', 'enabled')).toBe(false)
  })
})

const kinds: ThingKind[] = [
  { kind: 'ticket', name: 'Ticket', worker: 'Kanban', ready: true, why: '' },
  { kind: 'pull', name: 'Pull request', worker: 'GitHub', ready: false, why: 'Sign in to GitHub first.' },
  { kind: 'file', name: 'File', worker: 'Storage', ready: true, why: '' },
]
const item = (id: string, title: string, more: Partial<ThingItem> = {}): ThingItem => ({
  id,
  title,
  text: '',
  hint: '',
  opens: false,
  ...more,
})
const card = (id: string) => ({
  ...{ kind: 'ticket', id, key: id.toUpperCase(), title: `Ticket ${id}`, text: '', state: 'Doing', tone: 'neutral' },
  ...{ url: '', lanes: ['To do', 'Doing'], marks: [], rows: [] },
})
function shop(): World {
  const w = world()
  w.status = { ...w.status, can: { ...w.status.can, things: true } }
  w.kinds = kinds
  return w
}

describe('"Add to the message"', () => {
  test('makes something to press out of a few words, or begins one', async () => {
    const { host } = await general()
    await tap(host, 'attach')
    expect(host.prop('add', 'open')).toBe(true)
    await type(host, 'make-text', 'red, blue or green')
    await tap(host, 'make')
    expect([host.prop('add', 'open'), options(host)]).toEqual([false, ['Red', 'Blue', 'Green']])
    // A message has one: a second would take the place of the first.
    await tap(host, 'attach')
    expect([has(host, 'make'), has(host, 'make-text'), has(host, 'add-files')]).toEqual([false, false, true])
    await host.emit('add', 'dismiss')
    await tap(host, 'ask-out')
    await tap(host, 'attach')
    await type(host, 'make-text', 'Do we ship today?')
    await host.submit('make-text')
    await host.tick(20)
    expect([host.prop('ask-question', 'value'), options(host)]).toEqual(['Do we ship today?', ['Yes', 'No']])
  })

  test('has what is ready of the other workers, and says of the rest why it is not', async () => {
    const { host } = await general(shop())
    await tap(host, 'attach')
    expect(['kind-ticket', 'kind-pull', 'kind-file', 'not-pull'].map((tag) => has(host, tag))).toEqual([
      true,
      false,
      true,
      true,
    ])
    expect(host.findAll({ type: 'Text' }).some((t) => t.props?.text === 'Sign in to GitHub first.')).toBe(true)
    const none = shop()
    none.kinds = kinds.map((k) => ({ ...k, ready: false }))
    const bare = await general(none)
    await tap(bare.host, 'attach')
    expect(['kind-ticket', 'not-pull', 'make'].map((tag) => has(bare.host, tag))).toEqual([false, false, true])
  })

  test('looks for one, and puts its card into the message, five at most', async () => {
    const asked: unknown[] = []
    const search = (p: { text: string }) => {
      asked.push(p)
      return { items: ['a', 'b', 'c', 'd', 'e', 'f'].map((id) => item(id, `Ticket ${id}`, { hint: id })), more: true }
    }
    const { host, did } = await general(shop(), { 'thing::search': search, 'thing::get': (p) => card(p.id) })
    const add = async (id: string) => {
      await tap(host, 'attach')
      await tap(host, 'kind-ticket')
      await tap(host, `item-${id}`)
    }
    await tap(host, 'attach')
    await tap(host, 'kind-ticket')
    await type(host, 'add-search', 'sl')
    await type(host, 'add-search', 'slow')
    await host.tick(300)
    // What was typed on the way is not asked for.
    expect(asked).toEqual([
      { kind: 'ticket', text: '' },
      { kind: 'ticket', text: 'slow' },
    ])
    await tap(host, 'item-a')
    expect([did('thing::get'), host.prop('add', 'open'), has(host, 'carried-0')]).toEqual([
      [{ kind: 'ticket', id: 'a' }],
      false,
      true,
    ])
    for (const id of ['b', 'c', 'd', 'e', 'f']) await add(id)
    expect([has(host, 'carried-4'), has(host, 'carried-5'), host.toasts.at(-1)?.text]).toEqual([
      true,
      false,
      'A message has at most 5 cards.',
    ])
    await host.emit('add', 'dismiss')
    await tap(host, 'take-off-1')
    await type(host, 'message', 'look')
    await tap(host, 'send')
    expect((did('message::send')[0] as { things: { id: string }[] }).things.map((t) => t.id)).toEqual([
      'a',
      'c',
      'd',
      'e',
    ])
    expect(has(host, 'carried-0')).toBe(false)
  })

  test('one taken out before it came goes from the worker when it is there', async () => {
    let there = (_: unknown) => {}
    const { host, did } = await general(shop(), {
      'thing::search': () => ({ items: [item('shop.png', 'shop.png')], more: false }),
      'thing::file': () =>
        new Promise((done) => {
          there = done
        }),
      'file::drop': () => ({ ok: true }),
    })
    await tap(host, 'attach')
    await tap(host, 'kind-file')
    await tap(host, 'item-shop.png')
    await tap(host, 'take-out--1')
    expect([has(host, 'how'), did('file::drop')]).toEqual([false, []])
    there({ id: 'f1', name: 'shop.png', mime: 'image/png', size: 12 })
    await host.tick(20)
    expect([has(host, 'how'), did('file::drop')]).toEqual([false, [{ id: 'f1' }]])
  })

  test('none is dropped in silence when one more was added while the message was on its way back', async () => {
    let fail = (_: unknown) => {}
    const { host } = await general(shop(), {
      'thing::search': () => ({ items: ['a', 'b', 'c', 'd', 'e', 'f'].map((id) => item(id, id)), more: false }),
      'thing::get': (p) => card(p.id),
      'message::send': () =>
        new Promise((_, no) => {
          fail = no
        }),
    })
    const add = async (id: string) => {
      await tap(host, 'attach')
      await tap(host, 'kind-ticket')
      await tap(host, `item-${id}`)
    }
    for (const id of ['a', 'b', 'c', 'd', 'e']) await add(id)
    await tap(host, 'send')
    await add('f')
    fail(new Error('OFFLINE: The team can not be reached.'))
    await host.tick(20)
    // The worker says that they are too many; which one goes, the person says.
    expect([has(host, 'carried-4'), has(host, 'carried-5')]).toEqual([true, true])
  })

  test('goes into what holds others, and back', async () => {
    const search = (p: { inside?: string }) =>
      p.inside === undefined
        ? { items: [item('pictures', 'pictures', { opens: true })], more: false }
        : p.inside === 'pictures'
          ? { items: [item('pictures/2026/', '2026', { opens: true })], more: false }
          : { items: [item('pictures/2026/shop.png', 'shop.png', { hint: '12 KB' })], more: false }
    const file = { id: 'f1', name: 'shop.png', mime: 'image/png', size: 12_000 }
    const { host, did } = await general(shop(), { 'thing::search': search, 'thing::file': () => file })
    await tap(host, 'attach')
    await tap(host, 'kind-file')
    await tap(host, 'item-pictures')
    await tap(host, 'item-pictures/2026/')
    await tap(host, 'add-back')
    expect(did('thing::search').at(-1)).toEqual({ kind: 'file', text: '', inside: 'pictures' })
    await tap(host, 'item-pictures/2026/')
    await tap(host, 'item-pictures/2026/shop.png')
    // It is a file of the message as any other.
    expect(did('thing::file')).toEqual([{ conversation: 'general', id: 'pictures/2026/shop.png' }])
    expect(host.findAll('how').map((n) => n.props?.text)).toEqual(['12 KB'])
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([{ text: '', files: ['f1'] }])
  })

  test('says what went wrong, and that nothing was found', async () => {
    const w = shop()
    const { host } = await general(w, { 'thing::search': () => ({ items: [], more: false }) })
    w.failing['thing::search'] = 'Kanban does not answer.'
    await tap(host, 'attach')
    await tap(host, 'kind-ticket')
    expect(host.prop('add-error', 'text')).toBe('Kanban does not answer.')
    w.failing = {}
    await type(host, 'add-search', 'x')
    await host.tick(300)
    expect([has(host, 'add-error'), has(host, 'add-none')]).toEqual([false, true])
    await tap(host, 'add-back')
    expect(has(host, 'kind-ticket')).toBe(true)
  })

  test('one of Storage that can not come says why, and holds the message', async () => {
    const w = shop()
    const { host } = await general(w, {
      'thing::search': () => ({ items: [item('big.mov', 'big.mov')], more: false }),
      'thing::file': () => {
        throw new Error('FILE_TOO_LARGE: A file has at most 25 MB.')
      },
    })
    await tap(host, 'attach')
    await tap(host, 'kind-file')
    await tap(host, 'item-big.mov')
    expect(host.findAll('how').map((n) => n.props?.text)).toEqual(['A file has at most 25 MB.'])
    expect(host.prop('send', 'enabled')).toBe(false)
  })

  test('on a wide window it stands over the field, and its button closes it', async () => {
    const { host } = await general(shop())
    await host.env({ windowClass: 'wide', platform: 'web', width: 1368, height: 900 })
    await host.tick(20)
    await tap(host, 'attach')
    expect([host.prop('adding', 'width'), !!host.prop('add', 'open')]).toEqual([394, false])
    await tap(host, 'attach')
    expect(has(host, 'adding')).toBe(false)
  })
})
