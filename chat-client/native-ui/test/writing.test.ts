import { describe, expect, test } from 'vitest'
import type { DraftItem, Scheduled } from '../../ui/src/api'
import { command, draws13, message, open, person, teamEmoji, type World, world } from './fake'

type Host = Awaited<ReturnType<typeof open>>['host']
const PAUSE = 2_100
const clock = { zone: expect.any(String), hour12: expect.any(Boolean) }

const into = async (host: Host, id = 'general') => {
  await host.itemPress('conversations', id)
  await host.tick(20)
}
/** A newer app shows the mark as what it makes, with a ground while it is on. */
const isOn = (host: Host) => (draws13 ? host.prop('mark-bold', 'kind') === 'quiet' : host.prop('mark-bold', 'selected'))
const field = (host: Host, tag = 'message') =>
  draws13 && (tag === 'message' || tag === 'reply') ? host.field(tag).text : String(host.prop(tag, 'value'))
const type = async (host: Host, text: string, tag = 'message') => {
  await host.type(tag, text)
  await host.tick(20)
}
const press = async (host: Host, tag: string) => {
  await host.press(tag)
  await host.tick(20)
}
/** What is offered over the field, each with what is said of it. */
const offered = (host: Host) => {
  const hints = host.findAll('hint').map((n) => n.props?.text)
  return host
    .findAll({ type: 'ListRow' })
    .filter((c) => String(c.props?.testTag).startsWith('choice-'))
    .map((c, i) => `${c.props?.title}: ${hints[i] ?? ''}`)
}
const draft = (text: string, more: Partial<DraftItem> = {}): DraftItem => ({
  conversation: 'general',
  title: 'general',
  kind: 'open',
  thread: null,
  text,
  at: 1_798_000_000_000,
  ...more,
})
const later = (id: string, text: string, more: Partial<Scheduled> = {}): Scheduled => ({
  id,
  place: { conversation: 'general', title: 'general', kind: 'open', thread: null },
  text,
  at: 1_798_100_000_000,
  local: '2026-12-24T09:00',
  words: 'tomorrow at 9:00',
  problem: null,
  ...more,
})

describe('a draft', () => {
  test('goes to the worker when the person pauses, and when they go elsewhere', async () => {
    const w = world()
    const { host, did } = await open(w)
    await into(host)
    await type(host, 'hel')
    await host.tick(1000)
    await type(host, 'hello')
    expect(did('draft::set')).toEqual([])
    await host.tick(PAUSE)
    expect(did('draft::set')).toEqual([{ conversation: 'general', text: 'hello' }])
    await type(host, 'hello you')
    await into(host, 'dm')
    expect(did('draft::set').at(-1)).toEqual({ conversation: 'general', text: 'hello you' })
    expect(host.items('conversations').find((c) => (c as { key: string }).key === 'general')).toMatchObject({
      draft: true,
    })
  })

  test('of another machine is in the field, and follows what is written there', async () => {
    const w = world()
    w.drafts = [draft('from the Mac')]
    const { host, say } = await open(w)
    await into(host)
    expect(field(host)).toBe('from the Mac')
    w.drafts = [draft('from the Mac, longer')]
    await say({ type: 'personal', keys: ['draft:general'] })
    expect(field(host)).toBe('from the Mac, longer')
    w.drafts = []
    await say({ type: 'personal', keys: ['draft:general'] })
    expect(field(host)).toBe('')
  })

  test('never takes the place of what is being written here', async () => {
    const w = world()
    const { host, say, did } = await open(w)
    await into(host)
    await type(host, 'mine')
    w.drafts = [draft('theirs')]
    await say({ type: 'personal', keys: ['draft:general'] })
    expect(field(host)).toBe('mine')
    await host.tick(PAUSE)
    expect(did('draft::set')).toEqual([{ conversation: 'general', text: 'mine' }])
  })

  test('of the computer stays there when other words go from the phone', async () => {
    const w = world()
    const { host, did } = await open(w)
    await into(host)
    await type(host, 'mine')
    await host.tick(PAUSE)
    // The computer wrote at the same moment, and this app was not told.
    w.drafts = [draft('of the computer')]
    await host.press('send')
    await host.tick(PAUSE)
    expect(did('draft::set').at(-1)).toEqual({ conversation: 'general', text: '', was: 'mine' })
    expect(w.drafts.map((d) => d.text)).toEqual(['of the computer'])
    expect(field(host)).toBe('')
  })

  test('stays when the worker cannot be reached, and goes when it can', async () => {
    const w = world()
    w.failing['draft::set'] = 'away'
    const { host, did } = await open(w)
    await into(host)
    await type(host, 'kept')
    await host.tick(PAUSE)
    w.failing = {}
    await host.env({ online: false })
    await host.env({ online: true })
    await host.tick(50)
    expect(field(host)).toBe('kept')
    expect(did('draft::set').at(-1)).toEqual({ conversation: 'general', text: 'kept' })
    expect(w.drafts.map((d) => d.text)).toEqual(['kept'])
  })

  test('goes when the app is put away, for it may be closed next', async () => {
    const { host, did } = await open(world())
    await into(host)
    await type(host, 'half a thou')
    await host.env({ visible: false })
    await host.tick(20)
    expect(did('draft::set')).toEqual([{ conversation: 'general', text: 'half a thou' }])
  })

  test('of a thread is one of its own', async () => {
    const w = world()
    w.drafts = [draft('to all'), draft('to them', { thread: 'a' })]
    const { host, did } = await open(w)
    await into(host)
    expect(field(host)).toBe('to all')
    await host.itemPress('messages', 'a', 'menu')
    await host.tick(20)
    await press(host, 'menu-reply')
    expect(field(host, 'reply')).toBe('to them')
    await type(host, 'to them, too', 'reply')
    await host.tick(PAUSE)
    expect(did('draft::set')).toEqual([{ conversation: 'general', thread: 'a', text: 'to them, too' }])
  })

  test('of another team does not stay', async () => {
    const w = world()
    w.drafts = [draft('for them')]
    const { host, say, did } = await open(w)
    w.drafts = []
    w.status = { ...w.status, team: { id: 'team:2', name: 'ana', host: 'other' } }
    await say({ type: 'status', status: w.status })
    await into(host)
    expect(field(host)).toBe('')
    await host.tick(PAUSE)
    expect(did('draft::set')).toEqual([])
  })
})

describe('what is offered over the field', () => {
  test('people, and how many everyone is', async () => {
    const w = world()
    const caio = { name: 'caio', display_name: 'Caio Lima' }
    w.people.push(person(caio, { active_now: true }))
    w.conversations[0].people.push(caio)
    const { host } = await open(w)
    await into(host)
    await type(host, 'thanks @')
    expect(offered(host)).toEqual([
      'Bia: In this conversation',
      'Caio Lima: In this conversation',
      '@channel: Everyone here, 2 people',
      '@here: Who is active now, 1 person',
    ])
    await type(host, 'thanks @ca')
    expect(offered(host)).toEqual(['Caio Lima: In this conversation'])
    await press(host, 'choice-caio')
    expect(field(host)).toBe('thanks @caio ')
    expect(offered(host)).toEqual([])
  })

  test('emoji, those of the team first and as a name', async () => {
    const w = world()
    w.emoji = [teamEmoji('robot-team')]
    const { host } = await open(w)
    await into(host)
    await type(host, 'done :ro')
    expect(offered(host).slice(0, 2)).toEqual([':robot-team:: Team', ':rocket:: '])
    await press(host, 'choice-:robot-team:')
    expect(field(host)).toBe('done :robot-team: ')
  })

  test('emoji, when all of them cannot be had: they are asked for once for each letter', async () => {
    let asked = 0
    const { host } = await open(
      world(),
      {},
      {
        'emoji::all': () => {
          asked += 1
          throw new Error('not now')
        },
      },
    )
    await into(host)
    await type(host, 'done :r')
    expect(asked).toBe(1)
    await type(host, 'done :ro')
    expect(asked).toBe(2)
    expect(offered(host)[0]).toBe(':rocket:: ')
  })

  test('commands, with what the first one does', async () => {
    const w = world()
    w.commands.push(command('topic', '/topic', 'Say what this channel is for', 1, false))
    const { host } = await open(w)
    await into(host)
    await type(host, '/m')
    expect(offered(host)[0]).toBe('/me: Say what you do, in one line in italics')
    expect(offered(host).map((c) => c.split(':')[0])).toEqual(['/me', '/msg @ana', '/mute'])
    expect(host.findAll('over')).toHaveLength(0)
    expect(host.prop('send', 'enabled')).toBe(false)
    await press(host, 'choice-me')
    expect(field(host)).toBe('/me ')
    // What a line still needs, the worker says when it is sent.
    expect(host.prop('send', 'enabled')).toBe(true)
    await type(host, '/topic x')
    expect(host.prop('over', 'text')).toBe('/topic does nothing here.')
  })
})

describe('a command', () => {
  const said = async (w: World, text: string, ui = {}) => {
    const all = await open(w, ui)
    await into(all.host)
    await type(all.host, text)
    await press(all.host, 'send')
    return all
  }

  test('is run, not sent, and what comes of it stands over the field', async () => {
    const w = world()
    w.ran.say = 'This conversation is muted.'
    const { host, did } = await said(w, '/mute')
    expect(did('command::run')).toEqual([{ conversation: 'general', text: '/mute', ...clock, id: expect.any(String) }])
    expect(did('message::send')).toEqual([])
    expect(field(host)).toBe('')
    expect(host.prop('over', 'text')).toBe('This conversation is muted.')
    await type(host, 'n')
    expect(host.findAll('over')).toHaveLength(0)
  })

  test('that went wrong says why, and stays', async () => {
    const w = world()
    w.failing['command::run'] = 'Nobody is called xy.'
    const { host } = await said(w, '/msg @xy hello')
    expect(host.prop('over', 'text')).toBe('Nobody is called xy.')
    expect(field(host)).toBe('/msg @xy hello')
  })

  test('that leads to another conversation opens it', async () => {
    const w = world()
    w.ran.open = 'dm'
    const { host } = await said(w, '/msg @bia hello')
    expect(host.prop('message', 'placeholder')).toBe('Message Bia')
  })

  test('to leave asks first', async () => {
    const w = world()
    w.ran.leave = true
    const answers = [false, true]
    const { host, did } = await said(w, '/leave', { confirm: () => answers.shift() })
    expect(did('conversation::leave')).toEqual([])
    await type(host, '/leave')
    await press(host, 'send')
    expect(did('conversation::leave')).toEqual([{ conversation: 'general' }])
  })

  test('that is none can go as a message, and a path is one', async () => {
    const w = world()
    const { host, did } = await open(w)
    await into(host)
    await type(host, '/xyz')
    expect(host.prop('over', 'text')).toBe('No command is called /xyz.')
    expect(host.prop('send', 'enabled')).toBe(false)
    await press(host, 'as-message')
    await type(host, '/usr/bin')
    expect(host.findAll('over')).toHaveLength(0)
    await press(host, 'send')
    expect(did('message::send').map((m) => m.text)).toEqual(['/xyz', '/usr/bin'])
    expect(did('command::run')).toEqual([])
  })
})

describe('telling many people', () => {
  test('is asked about, and nothing goes without a yes', async () => {
    const w = world()
    const many = Array.from({ length: 11 }, (_, i) => ({ name: `p${i}`, display_name: `P ${i}` }))
    w.people.push(...many.map((p) => person(p)))
    w.conversations[0].people.push(...many)
    const asked: string[] = []
    const answers = [false, true]
    const confirm = (q: { title: string }) => {
      asked.push(q.title)
      return answers.shift()
    }
    const { host, did } = await open(w, { confirm })
    await into(host)
    await type(host, '@channel lunch')
    await press(host, 'send')
    expect([did('message::send').length, field(host)]).toEqual([0, '@channel lunch'])
    await press(host, 'send')
    expect(did('message::send')).toHaveLength(1)
    expect(asked).toEqual(['Tell 12 people?', 'Tell 12 people?'])
  })
})

describe('under the words', () => {
  test('mentions, puts emoji, and shows the marks', async () => {
    const w = world()
    w.emoji = [teamEmoji('lgtm')]
    const { host } = await open(w, {})
    await into(host)
    // A phone writes the @ itself.
    expect(host.findAll('mention')).toHaveLength(0)
    await host.env({ width: 1280, windowClass: 'wide' })
    await host.tick(20)
    await type(host, 'hi')
    await press(host, 'mention')
    expect(field(host)).toBe('hi @')
    await type(host, 'fine')
    await press(host, 'add-emoji')
    expect(host.prop('emoji', 'open')).toBe(true)
    await press(host, 'emoji-:lgtm:')
    expect([field(host), host.prop('emoji', 'open')]).toEqual(['fine :lgtm: ', false])
    expect(host.findAll('formatting')).toHaveLength(0)
    await press(host, 'format')
    await press(host, 'mark-bold')
    expect([field(host), isOn(host)]).toEqual([draws13 ? 'fine :lgtm: ****' : 'fine :lgtm: **', true])
    if (draws13) await host.field('message').type('really')
    else await type(host, 'fine :lgtm: **really')
    await press(host, 'mark-bold')
    expect([field(host).trim(), isOn(host)]).toEqual(['fine :lgtm: **really**', false])
  })

  test('puts a link on the last word, and takes only an address', async () => {
    const answers = ['not an address', 'example.com/plan']
    const { host } = await open(world(), { prompt: () => answers.shift() })
    await into(host)
    await type(host, 'read the plan')
    await press(host, 'format')
    await press(host, 'mark-link')
    expect(field(host)).toBe('read the plan')
    expect(host.toasts.at(-1)?.text).toBe('That is no address.')
    await press(host, 'mark-link')
    expect(field(host)).toBe('read the [plan](https://example.com/plan)')
  })

  test('sends later, at a usual time or a picked one', async () => {
    const w = world()
    const { host, did } = await open(w)
    await into(host)
    await type(host, 'good morning')
    await press(host, 'wait')
    expect(host.prop('send-later', 'open')).toBe(true)
    await press(host, 'when Tomorrow at 9:00')
    const waits = { conversation: 'general', text: 'good morning', at: 1_798_100_000_000, ...clock }
    expect(did('schedule::add')).toEqual([waits])
    expect([field(host), host.prop('send-later', 'open')]).toEqual(['', false])
    await type(host, 'and again')
    await press(host, 'wait')
    await press(host, 'when-pick')
    expect(host.prop('when-words', 'text')).toBe(
      'Goes out tomorrow at 9:00. One of your machines has to be on at that time.',
    )
    await press(host, 'when-choose')
    expect(did('schedule::add').at(-1)).toMatchObject({ text: 'and again' })
    expect(did('message::send')).toEqual([])
  })

  test('keeps the words when they could not be scheduled, and offers nothing for later without words', async () => {
    const w = world()
    w.failing['schedule::add'] = 'That time has passed.'
    const { host } = await open(w)
    await into(host)
    expect(host.prop('wait', 'enabled')).toBe(false)
    await type(host, 'good morning')
    await press(host, 'wait')
    await press(host, 'when Tomorrow at 9:00')
    expect(field(host)).toBe('good morning')
    expect(host.toasts.at(-1)?.text).toBe('That time has passed.')
  })
})

describe('drafts and sent', () => {
  const seen = (host: Host) =>
    (host.items('written') as { title: string; subtitle: string }[]).map((l) => `${l.title} | ${l.subtitle}`)
  const more = async (host: Host, key: string) => {
    await host.itemPress('written', key, { type: 'IconButton' })
    await host.tick(20)
  }

  test('is in the list only when there is something', async () => {
    const w = world()
    const { host, say } = await open(w)
    expect(host.findAll('view-drafts')).toEqual([])
    w.drafts = [draft('**one**')]
    w.scheduled = [later('s', 'two')]
    await say({ type: 'personal', keys: [] })
    expect(host.prop('view-drafts', 'a11yLabel')).toBe('Drafts and sent, 2 begun')
    await press(host, 'view-drafts')
    expect(host.prop('tabs', 'options')).toEqual(['Drafts 1', 'Scheduled 1', 'Sent'])
    expect(seen(host)).toEqual(['one | #general'])
  })

  test('a draft opens its field, and is deleted with a way back', async () => {
    const w = world()
    w.drafts = [draft('one'), draft('in the thread', { conversation: 'dm', title: 'Bia', kind: 'direct', thread: 'a' })]
    const { host, did } = await open(w, { toast: () => true })
    await press(host, 'view-drafts')
    expect(seen(host)).toEqual(['one | #general', 'in the thread | Bia, in a thread'])
    await more(host, 'general')
    await press(host, 'delete')
    expect(did('draft::set')).toEqual([
      { conversation: 'general', text: '' },
      { conversation: 'general', text: 'one' },
    ])
    await host.itemPress('written', 'general')
    await host.tick(20)
    expect(field(host)).toBe('one')
  })

  test('the line over the field leads to what waits', async () => {
    const w = world()
    w.scheduled = [later('late', 'not gone', { problem: 'Not sent: no machine of yours was on yesterday at 9:00.' })]
    w.scheduled.push(later('b', 'second'), later('a', 'first', { at: 1, words: 'today at 15:00' }))
    const { host, did } = await open(w)
    await into(host)
    expect(host.prop('goes-out', 'text')).toBe('2 messages go out, the first today at 15:00')
    await press(host, 'goes-out')
    expect(seen(host)).toEqual([
      'not gone | Not sent · #general',
      'second | Tomorrow at 9:00 · #general',
      'first | Today at 15:00 · #general',
    ])
    expect(host.prop('problems', 'text')).toBe('Not sent: no machine of yours was on yesterday at 9:00.')
    await more(host, 'b')
    await press(host, 'now')
    expect(did('schedule::change')).toEqual([{ id: 'b', now: true, ...clock }])
  })

  test('what waits gets other words, another time, or goes away', async () => {
    const w = world()
    w.scheduled = [later('a', 'first'), later('late', 'not gone', { problem: 'Not sent: it could not.' })]
    const answers = [false, true]
    const { host, did } = await open(w, { toast: () => true, confirm: () => answers.shift() })
    await press(host, 'view-drafts')
    await more(host, 'a')
    await press(host, 'edit')
    expect([host.prop('words', 'value'), host.prop('save', 'enabled')]).toEqual(['first', false])
    await type(host, 'other words', 'words')
    await press(host, 'save')
    expect(host.prop('more', 'open')).toBe(false)
    await more(host, 'a')
    await press(host, 'time')
    await press(host, 'when Tomorrow at 9:00')
    expect(did('schedule::change')).toEqual([
      { id: 'a', text: 'other words', ...clock },
      { id: 'a', at: 1_798_100_000_000, ...clock },
    ])
    await more(host, 'a')
    await press(host, 'delete')
    expect(did('schedule::remove')).toEqual([{ id: 'a' }])
    expect(did('schedule::add')).toEqual([{ conversation: 'general', text: 'first', at: 1_798_100_000_000, ...clock }])
    await more(host, 'late')
    await press(host, 'delete')
    expect(did('schedule::remove')).toHaveLength(1)
    await press(host, 'delete')
    expect(did('schedule::remove').at(-1)).toEqual({ id: 'late' })
    expect(did('schedule::add')).toHaveLength(1)
  })

  test('what was sent is read page by page, and again when that failed', async () => {
    const w = world()
    w.drafts = [draft('one')]
    w.sent = [message('x', 1, 'one'), message('y', 2, 'two'), message('z', 3, 'three', { thread: 'a' })]
    const { host } = await open(w)
    await press(host, 'view-drafts')
    await host.select('tabs', 2)
    await host.tick(20)
    expect(seen(host)).toEqual(['three | #general, in a thread', 'two | #general'])
    await press(host, 'earlier')
    expect(host.keys('written')).toEqual(['z', 'y', 'x'])
    expect(host.findAll('earlier')).toHaveLength(0)
  })
})

describe("the team's emoji", () => {
  test('are pictures in words, and names where there is no picture', async () => {
    const w = world()
    w.emoji = [teamEmoji('lgtm')]
    w.messages = [
      message('a', 1, 'It is :lgtm: and `:lgtm:` at https://a.dev/:lgtm: or :gone:', {
        reactions: [{ emoji: ':lgtm:', mine: false, people: [{ name: 'bia', display_name: 'Bia' }] }],
      }),
      message('b', 2, '```\n:lgtm:\n```'),
    ]
    const { host, say, did } = await open(w)
    await into(host)
    const row = (key: string) => (host.items('messages') as Record<string, any>[]).find((r) => r.key === key)
    expect(row('a')?.text.trim()).toBe('It is ![:lgtm:](emoji:lgtm) and `:lgtm:` at https://a.dev/:lgtm: or :gone:')
    expect(row('a')?.images['emoji:lgtm'].file.payload).toEqual({ file: 'file-lgtm' })
    expect(row('a')?.reaction0).toMatchObject(
      draws13 ? { text: ':lgtm:', count: '1' } : { text: ':lgtm: 1', count: '' },
    )
    expect(row('b')?.images).toEqual({})
    await host.itemPress('messages', 'a', 'reaction-0')
    await host.tick(20)
    expect(did('message::react')).toEqual([{ message: 'a', emoji: ':lgtm:', on: true }])
    w.emoji = []
    await say({ type: 'emoji' })
    expect(row('a')?.text).toContain('It is :lgtm: and')
  })
})

describe('what stands around the field', () => {
  test('who writes and the rule, only where a conversation has one', async () => {
    const { host } = await open(world())
    await into(host)
    expect(host.findAll('tray')).toHaveLength(0)
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    expect(host.findAll('tray')).toHaveLength(1)
    expect(host.findAll({ type: 'Text' }).map((t) => t.props?.text)).toContain('Encrypted end to end')
  })

  test('a computer sends with its keys: Enter alone is a new line', async () => {
    const { host, did } = await open(world())
    await into(host)
    await host.shortcut('mod+enter')
    expect(did('message::send')).toEqual([])
    await type(host, 'by hand')
    await host.shortcut('mod+enter')
    await host.tick(20)
    expect(did('message::send')).toMatchObject([{ conversation: 'general', text: 'by hand' }])
  })

  test('what is said of a command stands under its name where there is little room', async () => {
    const { host } = await open(world())
    await into(host)
    await host.env({ width: 1280, windowClass: 'wide' })
    await type(host, '/m')
    const me = () => host.findAll('choice-me')[0].props
    expect([me()?.title, me()?.subtitle]).toEqual(['/me', ''])
    await host.env({ width: 390, windowClass: 'compact' })
    expect([me()?.title, me()?.subtitle]).toEqual(['/me', 'Say what you do, in one line in italics'])
  })

  test('how much room is left, when it is little, and nothing goes that is too long', async () => {
    const { host, did } = await open(world())
    await into(host)
    await type(host, 'a'.repeat(9000))
    expect(host.prop('left', 'visible')).toBe(false)
    await type(host, 'a'.repeat(11_990))
    expect([host.prop('left', 'visible'), host.prop('left', 'text')]).toEqual([true, '10 left'])
    // An emoji is one letter, as the worker counts them.
    await type(host, `${'a'.repeat(11_990)}${'👍'.repeat(10)}`)
    expect([host.prop('left', 'text'), host.prop('send', 'enabled')]).toEqual(['0 left', true])
    await type(host, 'a'.repeat(12_001))
    expect([host.prop('left', 'text'), host.prop('send', 'enabled')]).toEqual(['-1 left', false])
    // Of a command, what others will read of it.
    await type(host, `/me ${'a'.repeat(12_000)}`)
    expect([host.prop('left', 'text'), host.prop('send', 'enabled')]).toEqual(['0 left', true])
    // What is no command goes as a message, but not when it is too long for one.
    const sent = did('message::send').length
    await type(host, `/nothing ${'a'.repeat(12_001)}`)
    await host.press('as-message')
    await host.tick(20)
    expect(did('message::send')).toHaveLength(sent)
  })
})
