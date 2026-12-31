import { describe, expect, test } from 'vitest'
import type { ThreadItem } from '../../ui/src/api'
import { message, open, person, world } from './fake'

/** The list without the views over it. */
const rowsOf = (host: { items: (tag: string) => unknown[] }) =>
  (host.items('conversations') as { key: string }[]).filter(
    ({ key }) => !['unreads', 'threads', 'activity', 'later'].includes(key),
  )
const keys = (host: Parameters<typeof rowsOf>[0]) => rowsOf(host).map((row) => row.key)

const texts = (items: unknown[]) => (items as { text: string }[]).map((i) => i.text)
/** Answers `actionMenu` with the action of this name, whatever its place. */
const pick = (...labels: string[]) => {
  const left = [...labels]
  return (menu: { actions: { label: string }[] }) => {
    const label = left.shift()
    return label === undefined ? -1 : menu.actions.findIndex((a) => a.label === label)
  }
}

describe('the list', () => {
  test('shows channels, direct messages and what can be joined, with what is unread', async () => {
    const { host } = await open(world())
    expect(keys(host)).toEqual([
      'section Channels',
      'general',
      'secret',
      'section Direct messages',
      'dm',
      'section Other channels',
      'news',
    ])
    expect(rowsOf(host)[1]).toMatchObject({ title: 'general', count: '1', hasCount: true })
  })

  test('a muted conversation says nothing of what is new', async () => {
    const w = world()
    w.conversations[0].muted = true
    const { host } = await open(w)
    expect(rowsOf(host)[1]).toMatchObject({ hasCount: false, muted: true })
  })

  test('what the person changes of their own list reads the conversations again, and nothing else', async () => {
    const w = world()
    const { host, say } = await open(w)
    const [listed, peopled] = [w.listed, w.peopled]
    w.conversations[0].title = 'general, starred'
    await say({ type: 'personal', keys: ['saved:a', 'draft-of:general'] })
    expect([w.listed, w.peopled]).toEqual([listed, peopled])
    await say({ type: 'personal', keys: ['star:general'] })
    expect([w.listed, w.peopled]).toEqual([listed + 1, peopled])
    expect(rowsOf(host)[1]).toMatchObject({ title: 'general, starred' })
    await say({ type: 'lists' })
    expect([w.listed, w.peopled]).toEqual([listed + 2, peopled + 1])
  })

  test('a machine that asks to come in is let in with its code', async () => {
    const w = world()
    w.waiting = [{ id: 'm2', name: "Ana's phone", code: 'AB12-CD34', at: 0 }]
    const { host, did } = await open(w)
    await host.press('see-machine')
    await host.tick(20)
    await host.press('approve')
    await host.tick(20)
    expect(did('machine::approve')).toEqual([{ id: 'm2', code: 'AB12-CD34' }])
    expect(host.findAll('approve')).toHaveLength(0)
  })

  test('a machine that is not theirs is turned away only after they are asked', async () => {
    const w = world()
    w.waiting = [{ id: 'm2', name: "Ana's phone", code: 'AB12-CD34', at: 0 }]
    const answers = [false, true]
    const { host, did } = await open(w, { confirm: () => answers.shift() })
    await host.press('see-machine')
    await host.tick(20)
    await host.press('dismiss')
    await host.tick(20)
    expect(did('machine::dismiss')).toEqual([])
    await host.press('dismiss')
    await host.tick(20)
    expect(did('machine::dismiss')).toEqual([{ id: 'm2' }])
  })

  test('a machine that came in is said once', async () => {
    const w = world()
    w.machines.push({ id: 'm3', name: 'Another Mac', this: false, recovery: false, added_at: 1, new: true })
    const { host, did } = await open(w)
    expect(host.prop('came-in', 'headline')).toBe('Another Mac came into your chat')
    await host.press('see-new-machine')
    await host.tick(20)
    expect(did('machine::seen')).toHaveLength(1)
  })

  test('the threads one is in are a page of their own, the new ones first', async () => {
    const w = world()
    const about = { count: 1, unread: 0, last_at: 1_798_000_009_000, people: [] }
    const item = (id: string, unread: number): ThreadItem => ({
      conversation: 'general',
      title: 'general',
      kind: 'open',
      muted: false,
      message: message(id, 1, `about ${id}`, { replies: { ...about, unread } }),
      last: message(`${id}1`, 4, 'an answer', { thread: id }),
    })
    w.threads = [item('a', 0), item('b', 2)]
    w.messages.push(message('b1', 4, 'an answer', { thread: 'b' }))
    w.threadSeen = 3
    const { host, did } = await open(w)
    expect((host.items('conversations') as { key: string }[]).find(({ key }) => key === 'threads')).toMatchObject({
      title: 'Threads',
      count: '2',
      hasCount: true,
    })
    await host.itemPress('conversations', 'threads')
    await host.tick(20)
    expect(host.keys('threads')).toEqual(['b', 'a'])
    await host.itemPress('threads', 'b')
    await host.tick(20)
    expect(host.keys('replies')).toEqual(['b', 'new', 'b1'])
    expect(did('thread::read')).toEqual([{ message: 'b' }])
    expect(did('conversation::read')).toEqual([])
  })

  test('of another team nothing stays, also while the lists of the next one do not come', async () => {
    const w = world()
    const { host, say } = await open(w)
    expect(host.keys('conversations')).toContain('dm')
    w.failing['conversation::list'] = 'not now'
    w.status = { ...w.status, team: { id: 'team:2', name: 'ana', host: 'other' } }
    await say({ type: 'status', status: w.status })
    expect(keys(host)).toEqual([])
    w.failing = {}
    w.conversations = [{ ...w.conversations[0], id: 'theirs' }]
    await say({ type: 'lists' })
    expect(keys(host)).toEqual(['section Channels', 'theirs'])
  })

  test('a worker that starts again takes nobody away from what they read', async () => {
    const w = world()
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    const { status } = w
    w.status = { ...status, stage: 'starting', team: null }
    await host.env({ visible: false })
    await host.env({ visible: true })
    await host.tick(20)
    expect(host.keys('messages')).toContain('b')
    w.status = status
    await host.env({ visible: false })
    await host.env({ visible: true })
    await host.tick(20)
    expect(host.keys('messages')).toContain('b')
  })

  test('when the worker does not answer, it says so and asks again', async () => {
    const w = world()
    w.failing.status = 'no such function'
    const { host } = await open(w)
    expect(host.find('no-worker')).toBeTruthy()
    w.failing = {}
    await host.press('retry')
    await host.tick(20)
    expect(host.keys('conversations')).toContain('general')
  })
})

describe('a conversation', () => {
  test('opens at what is new, tells that it was read, and hears the next message', async () => {
    const w = world()
    const { host, say, did } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.keys('messages')).toEqual(['a', 'new', 'b', 'c'])
    expect(did('conversation::read')).toEqual([{ conversation: 'general', seq: 3 }])
    await say({ type: 'messages', conversation: 'general', messages: [message('d', 4, 'and now')], gone: [] })
    expect(host.keys('messages').at(-1)).toBe('d')
    expect(did('conversation::read').at(-1)).toEqual({ conversation: 'general', seq: 4 })
    await say({
      type: 'messages',
      conversation: 'dm',
      messages: [message('x', 1, 'elsewhere', { conversation: 'dm' })],
      gone: ['a'],
    })
    expect(host.keys('messages')).toContain('a')
  })

  test('a line break stays one, and code stays as it was written', async () => {
    const w = world()
    w.messages = [message('a', 1, 'one\ntwo\n```\nx\ny\n```')]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(texts(host.items('messages'))[0]).toBe('one  \ntwo  \n```\nx\ny\n```')
  })

  test('what is written goes out once and the field is free at once', async () => {
    const { host, did } = await open(world())
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await host.type('message', '  olá, time  ')
    await host.press('send')
    await host.tick(20)
    expect(did('message::send')).toEqual([{ conversation: 'general', thread: null, text: 'olá, time' }])
    expect(host.prop('message', 'value')).toBe('')
  })

  test('what could not be sent comes back to the field, and the code of the error is not shown', async () => {
    const w = world()
    w.failing['message::send'] = 'the channel is archived'
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await host.type('message', 'olá')
    await host.press('send')
    await host.tick(20)
    expect(host.prop('message', 'value')).toBe('olá')
    expect(host.toasts.at(-1)?.text).toBe('The channel is archived')
  })

  test('a draft waits while another conversation is open', async () => {
    const { host } = await open(world())
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await host.type('message', 'half a thought')
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    expect(host.prop('message', 'value')).toBe('')
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.prop('message', 'value')).toBe('half a thought')
  })

  test('one can answer in a thread, react, edit and delete', async () => {
    const w = world()
    const menus = pick('React', 'Edit', 'Delete', 'Reply in a thread')
    const { host, did, say } = await open(w, { actionMenu: menus, confirm: () => true })
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    const menu = async (key: string) => {
      await host.itemPress('messages', key, { type: 'IconButton' })
      await host.tick(20)
    }
    await menu('b')
    await host.press('react-🎉')
    expect(host.prop('reactions', 'open')).toBe(false)
    expect(did('message::react')).toEqual([{ message: 'b', emoji: '🎉', on: true }])
    await menu('c')
    expect(host.prop('message', 'value')).toBe('mine')
    await host.type('message', 'mine, better')
    await host.press('send')
    await host.tick(20)
    expect(did('message::edit')).toEqual([{ message: 'c', text: 'mine, better' }])
    await menu('c')
    expect(did('message::delete')).toEqual([{ message: 'c' }])
    await menu('b')
    await host.type('reply', 'in the thread')
    await host.press('send-reply')
    await host.tick(20)
    expect(did('message::send')).toEqual([{ conversation: 'general', thread: 'b', text: 'in the thread' }])
    await say({
      type: 'messages',
      conversation: 'general',
      messages: [message('r', 5, 'a reply', { thread: 'b' })],
      gone: [],
    })
    expect(host.keys('replies')).toEqual(['b', 'r'])
  })

  test('a picture is fetched by the app itself, in parts, and is not kept', async () => {
    const w = world()
    const file = { id: 'f', name: 'tela.png', mime: 'image/png', size: 3000, width: 900, height: 500 }
    w.messages = [
      message('a', 1, '', { files: [file, { ...file, id: 'g', name: 'contrato.pdf', mime: 'application/pdf' }] }),
    ]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.items('messages')[0]).toMatchObject({
      hasText: false,
      picture: { fn: 'chat-client::file::part', payload: { message: 'a', file: 'f' } },
      file0: { on: true, name: 'contrato.pdf', size: '3 KB', icon: 'file-text' },
      file1: { on: false },
      hasMoreFiles: false,
    })
    expect(JSON.stringify(host.items('messages')[0])).not.toContain('"key":"f')
    // A tap shows it whole, on a page of its own, where it can be shared.
    await host.itemEmit('messages', 'a', { type: 'Image' }, 'press', [1, 1])
    await host.tick(20)
    expect(host.prop('picture', 'title')).toBe('tela.png')
    // Without a width of its own the desktop app takes one from the height, and cuts the picture.
    expect(host.prop('photo', 'width')).toBe(-1)
    expect(host.find('share')).toBeTruthy()
  })

  test('a reaction is a chip: a tap adds the same one, or takes theirs back', async () => {
    const w = world()
    const by = (emoji: string, mine: boolean) => ({ emoji, mine, people: [{ name: 'bia', display_name: 'Bia' }] })
    w.messages = [message('a', 1, 'done', { reactions: [by('🎉', false), by('👍', true)] })]
    const { host, did } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.items('messages')[0]).toMatchObject({
      reaction0: { on: true, text: '🎉 1', mine: false },
      reaction1: { on: true, text: '👍 1', mine: true },
      reaction2: { on: false },
    })
    await host.itemPress('messages', 'a', { testTag: 'reaction-0' })
    await host.itemPress('messages', 'a', { testTag: 'reaction-1' })
    await host.tick(20)
    expect(did('message::react')).toEqual([
      { message: 'a', emoji: '🎉', on: true },
      { message: 'a', emoji: '👍', on: false },
    ])
  })

  test('what an agent wrote for a person is marked, under the name and the picture of that person', async () => {
    const w = world()
    w.messages = [message('a', 1, 'a summary', { agent: true })]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.items('messages')[0]).toMatchObject({ name: 'Bia', agent: true })
  })

  test('what did not go out can be sent again without looking for a menu', async () => {
    const w = world()
    w.messages = [
      message('a', 0, 'hello', { person: { name: 'ana', display_name: 'Ana' }, error: 'no', outbox_id: 'o1' }),
    ]
    const { host, did } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.items('messages')[0]).toMatchObject({ failed: true, note: 'Not sent: no' })
    await host.itemPress('messages', 'a', { text: 'Send again' })
    await host.tick(20)
    expect(did('message::retry')).toEqual([{ id: 'o1' }])
  })

  test('who is writing is said under the title, where nothing moves for it', async () => {
    const { host, say } = await open(world())
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    expect(host.prop('conversation', 'subtitle')).toBe('Encrypted')
    await say({ type: 'typing', conversation: 'dm', thread: null, person: { name: 'bia', display_name: 'Bia' } })
    expect(host.prop('conversation', 'subtitle')).toBe('Bia is writing…')
  })

  test('a change made with a key that is not accepted says so', async () => {
    const w = world()
    w.messages = [message('a', 1, '', { happened: 'renamed the channel to x', doubt: 'changed_key' })]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.items('messages')[0]).toMatchObject({
      kind: 2,
      note: expect.stringMatching(/key you have not accepted/),
    })
  })

  test('a link opens only as a web address', async () => {
    const w = world()
    w.messages = [message('a', 1, '[x](javascript:alert) https://iii.dev')]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await host.itemEmit('messages', 'a', { type: 'Markdown' }, 'link', ['javascript:alert'])
    expect(host.opened).toEqual([])
    await host.itemEmit('messages', 'a', { type: 'Markdown' }, 'link', ['https://iii.dev'])
    await host.tick(20)
    expect(host.opened).toHaveLength(1)
  })

  test('a channel is read before it is joined, and one that is closed says why', async () => {
    const w = world()
    w.conversations[3].blocked = 'Bia is not on the team any more.'
    const { host, did } = await open(w)
    await host.itemPress('conversations', 'news')
    await host.tick(20)
    expect(host.findAll('message')).toHaveLength(0)
    await host.press('join')
    expect(did('conversation::join')).toEqual([{ conversation: 'news' }])
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    expect(host.prop('closed', 'detail')).toBe('Bia is not on the team any more.')
  })

  test('older messages come when one scrolls up', async () => {
    const w = world()
    w.messages = Array.from({ length: 120 }, (_, i) => message(`m${i + 1}`, i + 1, `n ${i + 1}`))
    w.conversations[0].unread = 0
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.keys('messages')).toHaveLength(50)
    await host.emit('messages', 'startReached')
    await host.tick(20)
    await host.emit('messages', 'startReached')
    await host.tick(20)
    await host.emit('messages', 'startReached')
    await host.tick(20)
    expect(host.keys('messages')).toHaveLength(120)
    expect(host.keys('messages')[0]).toBe('m1')
  })
})

describe('setting up', () => {
  test('an invite for anybody asks for a name', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'no_team' }
    const { host, did } = await open(w)
    expect(host.prop('join-name', 'visible')).toBe(false)
    await host.type('invite', 'https://team/#idl_1')
    await host.tick(20)
    expect(host.prop('join-team', 'enabled')).toBe(false)
    await host.type('join-name', ' ana ')
    await host.press('join-team')
    await host.tick(20)
    expect(did('team::join')).toEqual([{ invite: 'https://team/#idl_1', name: 'ana' }])
  })

  test('from an invite to the code that is shown once', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'no_team' }
    const { host, did } = await open(w)
    await host.type('invite', ' ws://team#idi_1 ')
    await host.press('join-team')
    await host.tick(20)
    expect(did('team::join')).toEqual([{ invite: 'ws://team#idi_1' }])
    await host.press('start')
    await host.tick(20)
    expect(host.prop('recovery-code', 'text')).toBe('ABCD-EFGH')
    expect(host.prop('done', 'enabled')).toBe(false)
    await host.toggle('saved')
    await host.press('done')
    await host.tick(20)
    expect(host.keys('conversations')).toContain('general')
  })

  test('a code nobody confirmed is shown again, until it is saved or left for later', async () => {
    const w = world()
    w.status = { ...w.status, code_not_kept: true }
    w.code = 'ABCD-EFGH'
    const { host, did } = await open(w)
    expect(host.prop('recovery-code', 'text')).toBe('ABCD-EFGH')
    await host.press('later')
    await host.tick(20)
    expect(host.keys('conversations')).toContain('general')
    await host.press('see-code')
    await host.tick(20)
    expect(host.prop('pending-code', 'text')).toBe('ABCD-EFGH')
    await host.press('have-code')
    await host.tick(20)
    expect(did('recovery::kept')).toHaveLength(1)
    expect(host.findAll('code-card')).toHaveLength(0)
  })

  test('a machine that was turned away can only leave', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'refused' }
    const { host, did } = await open(w)
    await host.press('leave-team')
    await host.tick(20)
    expect(did('team::leave')).toHaveLength(1)
  })

  test('who is not on the team any more is told so and can come back with an invite', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'blocked', error: { code: 'NOT_A_MEMBER', message: 'x' } }
    const { host } = await open(w)
    expect(host.find('invite')).toBeTruthy()
  })

  test('a new machine shows its code and goes on by itself', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'new_machine', pairing_code: 'AB12-CD34' }
    const { host, say } = await open(w)
    expect(host.prop('pairing-code', 'text')).toBe('AB12-CD34')
    w.status = { ...w.status, stage: 'ready' }
    await say({ type: 'status', status: w.status })
    expect(host.keys('conversations')).toContain('general')
  })
})

describe('new conversations, search and people', () => {
  test('a private channel with somebody in it', async () => {
    const w = world()
    w.people.push(person({ name: 'caio', display_name: 'Caio' }, { in_chat: false }))
    const { host, did } = await open(w, { actionMenu: pick('New channel') })
    await host.press('new')
    await host.tick(20)
    await host.type('name', 'Salários 2027')
    await host.toggle('private')
    await host.press('person-bia')
    expect(host.prop('person-bia', 'selected')).toBe(true)
    expect(host.prop('person-caio', 'enabled')).toBe(false)
    await host.press('create')
    await host.tick(20)
    expect(did('conversation::create')).toEqual([{ name: 'salários-2027', topic: '', private: true, people: ['bia'] }])
    expect(host.prop('conversation', 'title')).toBe('#salários-2027')
  })

  test('a message found opens its thread', async () => {
    const { host } = await open(world())
    await host.press('search')
    await host.tick(20)
    await host.type('query', 'line')
    await host.tick(300)
    expect(host.keys('hits')).toEqual(['b'])
    await host.itemPress('hits', 'b')
    await host.tick(20)
    expect(host.keys('replies')).toEqual(['b'])
  })

  test('two people compare their number', async () => {
    const { host, did } = await open(world(), { actionMenu: pick('People') })
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    await host.press('conversation-menu')
    await host.tick(20)
    await host.press('member-bia')
    await host.tick(20)
    expect(host.prop('safety', 'text')).toBe('11111 22222')
    await host.toggle('verified')
    expect(did('person::verify')).toEqual([{ person: 'bia', verified: true }])
  })

  test('offline is said once, and nothing is taken away', async () => {
    const w = world()
    w.status = { ...w.status, online: false }
    const { host } = await open(w)
    expect(host.find('offline')).toBeTruthy()
    expect(host.keys('conversations')).toContain('general')
  })
})

describe('coming in without an invite', () => {
  const team = { id: 'box:1', address: 'wss://box:1', computer: 'team-box', host: 'clara', name: null }
  const outside = () => {
    const w = world()
    w.status = { ...w.status, stage: 'no_team', team: null, me: null }
    return w
  }

  test('the teams of the account are there, and one is joined with a tap', async () => {
    const w = outside()
    w.found = { teams: [team], opened: 0, sign_in: false }
    const { host, did } = await open(w)
    expect(host.findAll('invite')).toHaveLength(0)
    await host.press('join-box:1')
    await host.tick(20)
    expect(did('team::join')).toEqual([{ invite: 'wss://box:1' }])
    expect(host.find('start')).toBeTruthy()
  })

  test('who is on the team from another machine goes straight to the chat', async () => {
    const w = outside()
    const { host, say } = await open(w)
    expect(host.find('no-team-found')).toBeTruthy()
    w.found = { teams: [], opened: 1, sign_in: false }
    await host.press('look-again')
    w.status = { ...world().status, stage: 'new_machine', pairing_code: 'AB12-CD34', locked: 2 }
    await say({ type: 'status', status: w.status })
    expect(host.keys('conversations')).toContain('general')
  })

  test('without a sign-in it says where, and looks again when the person comes back', async () => {
    const w = outside()
    w.found = { teams: [], opened: 0, sign_in: true }
    const { host } = await open(w)
    expect(host.find('sign-in')).toBeTruthy()
    w.found = { teams: [team], opened: 0, sign_in: false }
    await host.env({ visible: false })
    await host.env({ visible: true })
    await host.tick(20)
    expect(host.find('join-box:1')).toBeTruthy()
    expect(host.findAll('sign-in')).toHaveLength(0)
  })

  test('a look that fails is not told as no team', async () => {
    const w = outside()
    w.failing['team::find'] = 'iii cloud took too long to answer.'
    const { host } = await open(w)
    expect(host.prop('no-team-found', 'text')).toContain('could not be looked up')
    expect(host.find('look-again')).toBeTruthy()
    expect(host.find('invite')).toBeTruthy()
  })

  test('a look that fails after signing in does not ask to sign in again', async () => {
    const w = outside()
    w.found = { teams: [], opened: 0, sign_in: true }
    const { host } = await open(w)
    expect(host.find('sign-in')).toBeTruthy()
    w.failing['team::find'] = 'iii cloud took too long to answer.'
    await host.press('look-again')
    await host.tick(20)
    expect(host.findAll('sign-in')).toHaveLength(0)
    expect(host.prop('no-team-found', 'text')).toContain('could not be looked up')
  })

  test('an invite can be pasted all the same', async () => {
    const w = outside()
    w.found = { teams: [team], opened: 0, sign_in: false }
    const { host, did } = await open(w)
    await host.press('have-invite')
    await host.type('invite', 'wss://box:1#idi_x')
    await host.press('join-team')
    await host.tick(20)
    expect(did('team::join')).toEqual([{ invite: 'wss://box:1#idi_x' }])
  })

  test('a person hands the way in to others', async () => {
    const w = world()
    const { host } = await open(w, { actionMenu: pick('Invite people', 'Invite people') })
    await host.press('new')
    await host.tick(20)
    expect(host.shared[0]).toMatchObject({ title: 'Team chat' })
    expect((host.shared[0] as { text: string }).text).toContain(w.link)
    w.link = null
    await host.press('new')
    await host.tick(20)
    expect(host.shared).toHaveLength(1)
    expect(host.toasts.at(-1)?.text).toContain('invites only')
  })
})

describe('a machine that waits to be let in', () => {
  const waits = () => {
    const w = world()
    w.status = { ...w.status, stage: 'new_machine', pairing_code: 'AB12-CD34', locked: 2 }
    w.conversations = [{ ...w.conversations[0], blocked: 'Let this machine in to write here.' }]
    return w
  }

  test('shows the open channels, the code, and what waits', async () => {
    const { host } = await open(waits())
    expect(keys(host)).toEqual(['section Channels', 'general', 'section Not open here yet', 'locked'])
    expect(rowsOf(host)[3]).toMatchObject({ title: '2 private conversations' })
    expect(host.prop('outside', 'headline')).toContain('AB12-CD34')
    expect(host.prop('new', 'visible')).toBe(false)
    expect(host.prop('machines', 'visible')).toBe(false)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.keys('messages')).toContain('b')
    expect(host.find('read-only')).toBeTruthy()
    expect(host.findAll('not-in')).toHaveLength(0)
    expect(host.findAll('message')).toHaveLength(0)
  })

  test('offers nothing that only a machine that is in can do', async () => {
    const w = waits()
    w.machines = w.machines.map((m) => ({ ...m, new: true }))
    const offered: string[][] = []
    const actionMenu = (menu: { actions: { label: string }[] }) => {
      offered.push(menu.actions.map((a) => a.label))
      return null
    }
    const { host, did } = await open(w, { actionMenu })
    expect(host.findAll('came-in')).toHaveLength(0)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    for (const key of ['b', 'c']) await host.itemPress('messages', key, { type: 'IconButton' })
    await host.tick(20)
    expect(offered).toHaveLength(2)
    for (const label of ['React', 'Edit', 'Delete']) expect(offered.flat()).not.toContain(label)
    expect(offered.flat()).toContain('Copy text')
    expect(did('message::react')).toHaveLength(0)
  })

  test('can leave, when it is not theirs', async () => {
    const { host, did } = await open(waits())
    await host.press('let-in')
    await host.tick(20)
    await host.press('leave-team')
    await host.tick(20)
    expect(did('team::leave')).toHaveLength(1)
  })

  test('is let in from there with the recovery code, and the page goes when it is', async () => {
    const w = waits()
    const { host, say, did } = await open(w)
    await host.itemPress('conversations', 'locked')
    await host.tick(20)
    await host.type('recovery', 'abcd')
    await host.press('recover')
    await host.tick(20)
    expect(did('setup::recover')).toEqual([{ recovery_code: 'abcd' }])
    w.status = { ...w.status, stage: 'ready', pairing_code: null, locked: null }
    w.conversations = world().conversations
    await say({ type: 'status', status: w.status })
    expect(host.findAll('let-in-page')).toHaveLength(0)
    expect(host.keys('conversations')).toContain('dm')
    expect(host.keys('conversations')).not.toContain('locked')
    expect(host.findAll('outside')).toHaveLength(0)
  })
})
