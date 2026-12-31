/** Nothing is done twice, nothing that was written is lost, and what went wrong is said as a person would. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, test } from 'vitest'
import type { DraftItem } from '../../ui/src/api'
import { channel, message, open, person, pick, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']
const ana = { name: 'ana', display_name: 'Ana' }
const bia = { name: 'bia', display_name: 'Bia Ramos' }
const into = async (host: Host, id = 'general') => {
  await host.itemPress('conversations', id)
  await host.tick(20)
}
const press = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
const type = async (host: Host, text: string, tag = 'message') => {
  await host.type(tag, text)
  await host.tick(20)
}
/** Two presses before the first one was answered. The second may find a button that takes none. */
const twice = async (one: () => Promise<void>) => {
  await Promise.all([one(), one().catch(() => {})])
}
/** A call that is answered when the test says so. */
function slow() {
  const waiting: ((value: unknown) => void)[] = []
  return {
    answer: () => new Promise((done) => waiting.push(done)),
    go: () => waiting.splice(0).map((done) => done({ ok: true })),
  }
}
const away = () => {
  throw new HostError('ERROR', 'function_not_found: Function chat-client::status not found in namespace default.')
}

describe('a second press while the first is on its way does nothing', () => {
  test('when a channel is made or joined', async () => {
    const w = world()
    w.channels = [channel('design')]
    const making = slow()
    const joining = slow()
    const { host, did } = await open(
      w,
      {},
      { 'conversation::create': making.answer, 'conversation::join': joining.answer },
    )
    await host.mount('place', { conversation: 'news' })
    await host.tick(20)
    await twice(() => host.press('join'))
    joining.go()
    await host.tick(20)
    expect(did('conversation::join')).toHaveLength(1)

    await host.mount('channel')
    await type(host, 'releases', 'name')
    await twice(() => host.press('create'))
    making.go()
    await host.tick(20)
    expect(did('conversation::create')).toHaveLength(1)
  })

  test('when somebody leaves, or deletes a message', async () => {
    const w = world()
    w.messages = [message('c', 1, 'mine', { person: ana, mine: true })]
    const leaving = slow()
    const { host, did } = await open(
      w,
      { confirm: () => true, actionMenu: pick('Leave', 'More…') },
      { 'conversation::leave': leaving.answer },
    )
    await into(host)
    await host.itemPress('messages', 'c', 'menu')
    await host.tick(20)
    await press(host, 'more-delete').catch(() => {})
    await host.mount('details', { conversation: 'secret' })
    await host.tick(20)
    await twice(() => host.press('do-leave'))
    leaving.go()
    await host.tick(20)
    expect(host.dialogs).toHaveLength(1)
    expect(did('conversation::leave')).toHaveLength(1)
  })
})

describe('when the chat on this machine is not running', () => {
  test('it is said so, over the list and where one writes, and it goes on by itself', async () => {
    const w = world()
    w.people[0] = person(ana, { active_now: true })
    let runs = true
    const { host } = await open(
      w,
      {},
      {
        status: () => (runs ? w.status : away()),
        'message::send': () => (runs ? { ok: true } : away()),
        'draft::set': () => (runs ? { ok: true } : away()),
      },
    )
    expect(host.prop('me', 'status')).toBe('ok')
    await into(host)
    runs = false
    await type(host, 'Words that must stay')
    await press(host, 'send')
    expect(host.toasts.at(-1)?.text).toBe('The chat on this machine is not running. Your words stay here.')
    expect(host.prop('message', 'value')).toBe('Words that must stay')
    expect(host.prop('offline', 'headline')).toBe('The chat on this machine is not running.')
    expect(host.prop('me', 'status') ?? null).toBeNull()
    // What was read before is still there to read.
    expect(host.keys('messages')).toContain('a')
    runs = true
    await host.tick(5_100)
    expect(host.findAll('offline')).toHaveLength(0)
    expect(host.prop('me', 'status')).toBe('ok')
  })

  test('at the start it says that, and not what the engine said', async () => {
    const { host } = await open(world(), {}, { status: away })
    expect(host.prop('no-worker', 'description')).toBe('The chat on this machine is not running.')
  })

  test('the words are there again after the app was closed, until the worker has them', async () => {
    const w = world()
    w.failing['draft::set'] = 'away'
    const first = await open(w)
    await into(first.host)
    await type(first.host, 'half a thought')
    await first.host.env({ visible: false })
    await first.host.tick(20)
    const kept = Object.fromEntries(first.host.storage)
    expect(JSON.stringify(kept)).toContain('half a thought')

    w.failing = {}
    const { host, did } = await open(w, {}, {}, kept)
    await into(host)
    expect(host.prop('message', 'value')).toBe('half a thought')
    expect(did('draft::set').at(-1)).toMatchObject({ conversation: 'general', text: 'half a thought' })
    // Then they are nowhere on the device.
    expect(JSON.stringify(Object.fromEntries(host.storage))).not.toContain('half a thought')
  })

  test('so are words that another machine did not replace, and those stay in the worker', async () => {
    const w = world()
    const first = await open(w)
    await into(first.host)
    await type(first.host, 'said here')
    await first.host.tick(3_000)
    w.drafts = [{ conversation: 'general', title: 'general', kind: 'open', thread: null, text: 'said there', at: 1 }]
    await first.say({ type: 'personal', keys: ['draft:general'] })
    expect(first.host.prop('message', 'value')).toBe('said here')
    const kept = Object.fromEntries(first.host.storage)

    const { host, did } = await open(w, {}, {}, kept)
    const before = did('draft::set').length
    await into(host)
    expect(host.prop('message', 'value')).toBe('said here')
    await host.tick(3_000)
    expect(did('draft::set')).toHaveLength(before)
    // Going on with them makes them the ones of all machines.
    await type(host, 'said here, too')
    await host.tick(3_000)
    expect(did('draft::set').at(-1)).toMatchObject({ text: 'said here, too' })
    expect(JSON.stringify(Object.fromEntries(host.storage))).not.toContain('said here')
  })

  test('of another team nothing is put back', async () => {
    const w = world()
    const kept = { unsaved: { team: 'team:other', kept: [{ conversation: 'general', text: 'not here', at: 1 }] } }
    const { host } = await open(w, {}, {}, kept)
    await into(host)
    expect(host.prop('message', 'value')).toBe('')
    expect(JSON.stringify(Object.fromEntries(host.storage))).not.toContain('not here')
  })
})

test('what is typed here is not replaced by another machine for a minute, unless it goes on there', async () => {
  const after = async (wait: number, text: string) => {
    const w = world()
    const { host, say } = await open(w)
    await into(host)
    await type(host, 'I think')
    await host.tick(wait)
    w.drafts = [{ conversation: 'general', title: 'general', kind: 'open', thread: null, text, at: 1 }]
    await say({ type: 'personal', keys: ['draft:general'] })
    return host.prop('message', 'value')
  }
  expect(await after(3_000, 'Something else')).toBe('I think')
  expect(await after(3_000, 'I think we ship')).toBe('I think we ship')
  expect(await after(61_000, 'Something else')).toBe('Something else')
})

test('nobody is told that somebody writes while it may be a command', async () => {
  const { host, did } = await open(world())
  await into(host)
  for (const text of ['/', '/pau', '/pause 1h']) await type(host, text)
  expect(did('typing')).toHaveLength(0)
  await type(host, 'hello')
  expect(did('typing')).toHaveLength(1)
})

test('in an open channel no private one is offered, in a private one they are', async () => {
  const { host } = await open(world())
  await into(host)
  await type(host, '#se')
  expect(host.findAll('choice-secret')).toHaveLength(0)
  await into(host, 'secret')
  await type(host, '#se')
  expect(host.findAll('choice-secret')).toHaveLength(1)
})

describe('marks', () => {
  test('left open are closed when the message goes', async () => {
    const { host, did } = await open(world(), { actionMenu: pick('Formatting') })
    await into(host)
    await press(host, 'plus')
    await press(host, 'mark-bold')
    await type(host, '**left open')
    await press(host, 'send')
    expect(did('message::send')[0]).toMatchObject({ text: '**left open**' })
  })

  test('make room for what completes a word', async () => {
    const { host } = await open(world(), { actionMenu: pick('Formatting') })
    await into(host)
    await press(host, 'plus')
    expect(host.findAll('formatting')).toHaveLength(1)
    await type(host, '@b')
    expect([host.findAll('formatting').length, host.findAll('choices').length]).toEqual([0, 1])
    await type(host, 'b')
    expect(host.findAll('formatting')).toHaveLength(1)
  })

  test('and whatever else comes over the field move the end of the list, which follows a new last row', async () => {
    const { host, allKeys } = await open(world(), { actionMenu: pick('Formatting') })
    await into(host)
    const last = () => allKeys('messages').at(-1)
    const [before, seen] = [last(), new Set<unknown>()]
    for (const text of ['@b', 'b', 'b\nb\nb', 'b\nb\nb\nb']) {
      await type(host, text)
      seen.add(last())
    }
    expect(seen.size).toBe(4)
    expect(seen.has(before)).toBe(true)
    await type(host, '')
    await press(host, 'plus')
    expect(last()).not.toBe(before)
  })
})

describe('a half-done edit', () => {
  const editing = async (discard: boolean) => {
    const w = world()
    w.messages = [message('c', 1, 'as it was', { person: ana, mine: true })]
    const opened = await open(w, { confirm: () => discard, actionMenu: pick('More…') })
    const { host } = opened
    await into(host)
    await host.itemPress('messages', 'c', 'menu')
    await host.tick(20)
    await press(host, 'more-edit')
    return opened
  }

  test('is asked about when one goes back, and is there again', async () => {
    const { host, did } = await editing(false)
    await type(host, 'as it could be')
    await host.emit('split', 'dismiss')
    await host.tick(20)
    expect((host.dialogs[0] as { title: string }).title).toBe('Discard your changes?')
    expect(host.prop('message', 'value')).toBe('as it could be')
    expect(host.findAll('cancel-edit')).toHaveLength(1)
    await press(host, 'send')
    expect(did('message::edit')).toEqual([{ message: 'c', text: 'as it could be' }])
  })

  test('goes when one says so, and nothing is asked when nothing was changed', async () => {
    const { host } = await editing(true)
    await press(host, 'cancel-edit')
    expect(host.dialogs).toHaveLength(0)
    expect(host.findAll('cancel-edit')).toHaveLength(0)
  })
})

test('of a channel that somebody archives it is told where the words are', async () => {
  const w = world()
  const { host, say } = await open(w)
  await into(host, 'secret')
  await type(host, 'nearly done')
  w.conversations = w.conversations.map((c) => (c.id === 'secret' ? { ...c, archived: true } : c))
  await say({ type: 'lists' })
  await host.tick(20)
  expect(host.prop('closed', 'detail')).toBe('It can be read, not written in. What you wrote is in Drafts & sent.')
})

describe('somebody took the person out', () => {
  test('of the channel that is open: it says so, and what was written stays', async () => {
    const w = world()
    const { host, say, did } = await open(w)
    await into(host, 'secret')
    await type(host, 'nearly done')
    w.conversations = w.conversations.filter((c) => c.id !== 'secret')
    await say({ type: 'lists' })
    await host.tick(20)
    expect(host.toasts.at(-1)?.text).toBe('You are not in #secret any more. What you wrote is in Drafts & sent.')
    expect(host.findAll('conversation')).toHaveLength(0)
    expect(did('draft::set')).toEqual([{ conversation: 'secret', text: 'nearly done' }])
    // The drafts were read before that: the list knows better.
    w.drafts = [{ conversation: 'secret', title: 'secret', kind: 'private', thread: null, text: 'nearly done', at: 1 }]
    await say({ type: 'personal', keys: ['draft:secret'] })
    await host.mount('drafts')
    await host.tick(20)
    await host.itemPress('written', 'secret')
    await host.tick(20)
    expect([host.findAll('copy').length, host.findAll('edit').length]).toEqual([1, 0])
  })

  test('who left themselves is not told', async () => {
    const w = world()
    const { host } = await open(
      w,
      { confirm: () => true, actionMenu: pick('Leave') },
      {
        'conversation::leave': () => {
          w.conversations = w.conversations.filter((c) => c.id !== 'secret')
          return { ok: true }
        },
      },
    )
    await into(host, 'secret')
    await press(host, 'conversation-menu')
    expect(host.findAll('conversation')).toHaveLength(0)
    expect(host.toasts).toEqual([])
  })

  test('the draft can be copied and deleted, and leads nowhere', async () => {
    const w = world()
    w.drafts = [
      {
        conversation: 'x',
        title: 'salários',
        kind: 'private',
        thread: null,
        text: 'my words',
        at: 1,
        gone: true,
      } as DraftItem,
    ]
    const { host } = await open(w)
    await press(host, 'view-drafts').catch(() => host.mount('drafts'))
    await host.tick(20)
    expect((host.items('written') as { subtitle: string }[])[0].subtitle).toBe('You are not in #salários any more')
    await host.itemPress('written', 'x')
    await host.tick(20)
    expect(host.findAll('conversation')).toHaveLength(0)
    expect(host.findAll('edit')).toHaveLength(0)
    expect(host.findAll('delete')).toHaveLength(1)
    await press(host, 'copy')
    expect(host.clipboard).toEqual(['my words'])
  })
})

test('back from a draft leads to the drafts', async () => {
  const w = world()
  w.drafts = [{ conversation: 'general', title: 'general', kind: 'open', thread: null, text: 'half', at: 1 }]
  const { host } = await open(w)
  await host.mount('drafts')
  await host.tick(20)
  await host.itemPress('written', 'general')
  await host.tick(20)
  expect(host.prop('message', 'value')).toBe('half')
  await host.back()
  await host.tick(20)
  expect(host.findAll('drafts-page')).toHaveLength(1)
})

describe('small words', () => {
  test('marked unread is said, and so is that copies stay', async () => {
    const w = world()
    w.messages = [message('b', 1, 'theirs'), message('c', 2, 'mine', { person: ana, mine: true })]
    const { host } = await open(w, { actionMenu: pick('More…', 'More…') })
    await into(host)
    await host.itemPress('messages', 'b', 'menu')
    await host.tick(20)
    await press(host, 'more-unread')
    expect(host.toasts.at(-1)?.text).toBe('Marked unread')
    await host.itemPress('messages', 'c', 'menu')
    await host.tick(20)
    await press(host, 'more-delete')
    expect((host.dialogs[0] as { message: string }).message).toContain('Copies that somebody forwarded stay')
  })

  test('a reminder of another day says the day', async () => {
    const w = world()
    const at = 1_798_000_000_000
    w.days = [{ from: at - 1000, to: at + 3_600_000, label: 'Today' }]
    w.messages = [
      message('a', 1, 'now', { reminder: at + 5_000 }),
      message('b', 2, 'then', { reminder: at + 90_000_000 }),
    ]
    const { host } = await open(w)
    await into(host)
    const styles = (host.items('messages') as { key: string; remindStyle: number }[]).filter((r) =>
      'ab'.includes(r.key),
    )
    // As they go to the app: `time` and `dateTime`.
    expect(styles.map((r) => r.remindStyle)).toEqual([4, 5])
  })

  test('the sheet of a reminder has the words, not their marks', async () => {
    const w = world()
    w.messages = [message('b', 1, 'run **`make`** now', { person: bia })]
    const { host } = await open(w, { actionMenu: pick('More…') })
    await into(host)
    await host.itemPress('messages', 'b', 'menu')
    await host.tick(20)
    await press(host, 'more-remind')
    expect(host.findAll({ type: 'Text' }).map((t) => t.props?.text)).toContain('Bia Ramos: run make now')
  })
})
