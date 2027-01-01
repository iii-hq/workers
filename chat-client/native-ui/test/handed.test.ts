import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, test } from 'vitest'
import type { Held, ThingKind } from '../../ui/src/api'
import { message, open, person, talk, type World, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']

const kanban: ThingKind = { kind: 'ticket', name: 'Ticket', worker: 'Kanban', ready: true, why: '' }
const agents = [{ id: 'writer', name: 'Writer', about: 'Writes short answers' }]

function able(): World {
  const w = world()
  w.status = { ...w.status, can: { ...w.status.can, agents: true, things: true } }
  w.kinds = [kanban]
  w.messages = [message('m', 3, 'The page is slow\nsince Monday, on phones')]
  return w
}
async function into(w: World, id: string, ui: Record<string, unknown>, more: Record<string, (p: any) => unknown>) {
  const opened = await open(w, ui, more)
  await opened.host.itemPress('conversations', id)
  await opened.host.tick(20)
  return opened
}
const tap = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
/** The menu of the message, and one entry of it. */
const menu = async (host: Host, entry?: string) => {
  await host.itemPress('messages', 'm', 'menu')
  if (entry) await tap(host, `menu-${entry}`)
}
const isIn = (host: Host, entry: string) => host.findAll(`menu-${entry}`).length > 0
const field = (host: Host, tag = 'message') => host.prop(tag, 'value')

describe('"Give it to an agent"', () => {
  test('takes one and what to do, and leads to its chat', async () => {
    const ui = { toast: () => true }
    const { host, did } = await into(able(), 'general', ui, {
      'agent::list': () => ({ agents, why: '' }),
      'agent::give': () => ({ session: 's-1' }),
    })
    await menu(host, 'agent')
    expect([host.prop('give', 'open'), host.findAll('agent-').length, host.findAll('agent-writer').length]).toEqual([
      true,
      1,
      1,
    ])
    await tap(host, 'agent-writer')
    await host.type('agent-say', 'Say that we look into it')
    await tap(host, 'agent-give')
    expect(did('agent::give')).toEqual([{ message: 'm', agent: 'writer', say: 'Say that we look into it' }])
    expect(host.prop('give', 'open')).toBe(false)
    expect(host.toasts.at(-1)).toMatchObject({
      text: 'What it writes comes over the field, for you to send.',
      action: 'Open its chat',
    })
    expect(host.chats).toEqual([{ session: 's-1' }])
  })

  test('without a choice it is the usual one', async () => {
    const { host, did } = await into(
      able(),
      'general',
      {},
      {
        'agent::list': () => ({ agents: [], why: '' }),
        'agent::give': () => ({ session: 's-1' }),
      },
    )
    await menu(host, 'agent')
    await tap(host, 'agent-give')
    expect([did('agent::give'), host.chats]).toEqual([[{ message: 'm' }], []])
  })

  test('says why none can, and is not there where the worker has none', async () => {
    const why = 'The harness worker is not on this engine.'
    const { host } = await into(
      able(),
      'general',
      {},
      {
        'agent::list': () => ({ agents: [], why }),
      },
    )
    await menu(host, 'agent')
    expect([host.prop('no-agent', 'text'), host.findAll('agent-give').length]).toEqual([why, 0])

    const w = able()
    w.status = { ...w.status, can: { ...w.status.can, agents: false, things: false } }
    const none = await into(w, 'general', {}, {})
    await menu(none.host)
    expect([isIn(none.host, 'remind'), isIn(none.host, 'agent'), isIn(none.host, 'ticket')]).toEqual([
      true,
      false,
      false,
    ])
  })

  test('asks before the words of a private conversation leave it', async () => {
    const asks: string[] = []
    const says = [false, true]
    const ui = {
      confirm: (q: { message: string }) => {
        asks.push(q.message)
        return says.shift() ?? false
      },
    }
    const leaves = 'The words of this message go to the model of your agent.'
    const w = able()
    w.messages = [message('m', 3, 'between us', { conversation: 'secret' })]
    const { host, did } = await into(w, 'secret', ui, {
      'agent::list': () => ({ agents: [], why: '' }),
      'agent::give': (p: { sure?: boolean }) => {
        if (!p.sure) throw new Error(`LEAVES_PRIVATE: ${leaves}`)
        return { session: 's-1' }
      },
    })
    await menu(host, 'agent')
    await tap(host, 'agent-give')
    expect([asks, did('agent::give'), host.prop('give', 'open')]).toEqual([[leaves], [{ message: 'm' }], true])
    await tap(host, 'agent-give')
    expect(did('agent::give').at(-1)).toEqual({ message: 'm', sure: true })
    expect(host.prop('give', 'open')).toBe(false)
  })
})

describe('"Make a ticket of it"', () => {
  const made = {
    key: 'WEB-32',
    title: 'The page is slow on phones',
    url: 'https://team.example/web-32',
    thing: {
      ...{ kind: 'ticket', id: 'web-32', key: 'WEB-32', title: 'The page is slow on phones', text: '', state: 'To do' },
      ...{ tone: 'neutral', url: 'https://team.example/web-32', lanes: ['To do', 'Done'], marks: [], rows: [] },
    },
  }

  test('begins with the first line, and its card can go into the message', async () => {
    const { host, did } = await into(
      able(),
      'general',
      {},
      {
        'ticket::make': () => made,
      },
    )
    await menu(host, 'ticket')
    expect(host.prop('ticket-title', 'value')).toBe('The page is slow')
    await host.type('ticket-title', '')
    expect(host.prop('ticket-make', 'enabled')).toBe(false)
    await host.type('ticket-title', 'The page is slow on phones')
    await tap(host, 'ticket-make')
    expect(did('ticket::make')).toEqual([{ message: 'm', title: 'The page is slow on phones' }])
    expect([host.prop('ticket', 'title'), host.prop('ticket', 'subtitle')]).toEqual([made.title, 'WEB-32'])
    await tap(host, 'ticket-open')
    expect(host.opened).toEqual([made.url])
    await tap(host, 'ticket-say')
    expect([host.prop('make-ticket', 'open'), host.findAll('carried-0').length]).toEqual([false, 1])
    await tap(host, 'send')
    expect(did('message::send')).toMatchObject([{ text: '', things: [made.thing] }])
    expect(host.findAll('carried-0')).toEqual([])
  })

  test('asks for a private one, and stays when it could not be made', async () => {
    const w = able()
    w.messages = [message('m', 3, 'between us', { conversation: 'secret' })]
    let isFull = true
    const { host, did } = await into(
      w,
      'secret',
      { confirm: () => true },
      {
        'ticket::make': (p: { sure?: boolean }) => {
          if (!p.sure) throw new Error('LEAVES_PRIVATE: Everybody who sees the board reads it.')
          if (isFull) throw new Error('NO_BOARD: There is no board to put it on.')
          return made
        },
      },
    )
    await menu(host, 'ticket')
    await tap(host, 'ticket-make')
    expect(host.toasts.at(-1)?.text).toBe('There is no board to put it on.')
    expect([host.prop('make-ticket', 'open'), host.prop('ticket-title', 'value')]).toEqual([true, 'between us'])
    isFull = false
    await tap(host, 'ticket-make')
    expect(did('ticket::make').at(-1)).toEqual({ message: 'm', title: 'between us', sure: true })
    await tap(host, 'ticket-done')
    expect([host.prop('make-ticket', 'open'), host.findAll('carried-0').length]).toEqual([false, 0])
  })

  test('is not there without tickets on this engine', async () => {
    const w = able()
    w.kinds = [{ ...kanban, ready: false, why: 'Kanban is not on this engine.' }]
    const { host } = await into(w, 'general', {}, {})
    await menu(host)
    expect([isIn(host, 'agent'), isIn(host, 'ticket')]).toEqual([true, false])
  })
})

describe('what an agent wrote', () => {
  const held = (id: string, text: string, more: Partial<Held> = {}): Held => ({
    id,
    conversation: 'general',
    thread: null,
    text,
    by: 'Your agent',
    at: 1_798_000_000_000,
    ...more,
  })
  const calls = (w: World) => ({
    'held::send': (p: { id: string }) => {
      w.held = w.held.filter((h) => h.id !== p.id)
      return { message: message('new', 9, 'sent') }
    },
    'held::drop': (p: { id: string }) => {
      w.held = w.held.filter((h) => h.id !== p.id)
      return { ok: true }
    },
  })
  const told = { type: 'held', conversation: 'general', thread: null } as never

  test('comes over the field by itself, and goes when it is sent', async () => {
    const w = able()
    const { host, did, say } = await into(w, 'general', {}, calls(w))
    expect(host.findAll('held')).toEqual([])
    w.held = [held('h1', 'We look into it today.'), held('h2', 'Second')]
    await say(told)
    expect([host.prop('held-by', 'text'), host.prop('held-text', 'text')]).toEqual([
      'Your agent',
      'We look into it today.  ',
    ])
    await tap(host, 'held-send')
    expect(did('held::send')).toEqual([{ id: 'h1' }])
    expect(host.prop('held-text', 'text')).toBe('Second  ')
    await tap(host, 'held-drop')
    expect([did('held::drop'), host.findAll('held').length]).toEqual([[{ id: 'h2' }], 0])
  })

  test('goes into the field to be changed, behind what stands there', async () => {
    const w = able()
    w.held = [held('h1', 'We look into it.')]
    const { host, did } = await into(w, 'general', {}, calls(w))
    await host.type('message', 'Hi Bia,')
    await tap(host, 'held-change')
    expect([field(host), did('held::drop'), did('held::send'), host.findAll('held').length]).toEqual([
      'Hi Bia,\n\nWe look into it.',
      [{ id: 'h1' }],
      [],
      0,
    ])
  })

  test('is in the field also when the answer to the rest was lost, and once', async () => {
    const w = able()
    w.held = [held('h1', 'We look into it.')]
    let answer = (_: unknown) => {}
    const { host, did, say } = await into(
      w,
      'general',
      {},
      {
        'held::drop': () =>
          new Promise((_, no) => {
            answer = no
          }),
      },
    )
    await tap(host, 'held-change')
    await tap(host, 'held-change')
    expect([field(host), did('held::drop').length]).toEqual(['We look into it.', 1])
    // The worker did it, and its answer did not come.
    w.held = []
    answer(new HostError('timeout', "The engine didn't answer in time"))
    await say(told)
    expect([field(host), host.findAll('held').length]).toEqual(['We look into it.', 0])
  })

  test('is sent to many people only after the same question as what they write themselves', async () => {
    const w = able()
    const many = Array.from({ length: 12 }, (_, i) => ({ name: `p${i}`, display_name: `Person ${i}` }))
    w.people = many.map((p) => person(p))
    w.conversations = [talk('general', 'open', 'general', { people: many })]
    w.held = [held('h1', '@channel we ship today')]
    const says = [false, true]
    const asked: string[] = []
    const confirm = (q: { title: string }) => {
      asked.push(q.title)
      return says.shift() ?? false
    }
    const { host, did } = await into(w, 'general', { confirm }, calls(w))
    await tap(host, 'held-send')
    expect([asked.length, did('held::send'), host.findAll('held').length]).toEqual([1, [], 1])
    await tap(host, 'held-send')
    expect([asked.length, did('held::send'), host.findAll('held').length]).toEqual([2, [{ id: 'h1' }], 0])
  })

  test('for a thread stands in the thread, and not in the conversation', async () => {
    const w = able()
    w.held = [held('h1', 'In the thread', { thread: 'm' })]
    const { host, say } = await into(w, 'general', {}, calls(w))
    expect(host.findAll('held')).toEqual([])
    await menu(host, 'reply')
    expect(host.prop('held-text', 'text')).toBe('In the thread  ')
    w.held = [held('h2', 'Better', { thread: 'm' })]
    await say({ type: 'held', conversation: 'general', thread: 'm' } as never)
    expect(host.prop('held-text', 'text')).toBe('Better  ')
    await tap(host, 'held-change')
    expect([field(host, 'reply'), field(host)]).toEqual(['Better', ''])
  })

  test('stays when it could not go', async () => {
    const w = able()
    w.held = [held('h1', 'We look into it.')]
    const { host } = await into(w, 'general', {}, calls(w))
    w.failing['held::send'] = 'You are not in this channel.'
    await tap(host, 'held-send')
    expect([host.toasts.at(-1)?.text, host.findAll('held').length]).toEqual(['You are not in this channel.', 1])
  })
})
