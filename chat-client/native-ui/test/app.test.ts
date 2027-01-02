import { describe, expect, test } from 'vitest'
import type { ThreadItem } from '../../ui/src/api'
import { channel, draws13, linkOf, message, open, person, pick, world } from './fake'

/** The list without the views over it. */
const rowsOf = (host: { items: (tag: string) => unknown[] }) =>
  (host.items('conversations') as { key: string }[]).filter(
    ({ key }) => !['unreads', 'threads', 'activity', 'later'].includes(key),
  )
const keys = (host: Parameters<typeof rowsOf>[0]) => rowsOf(host).map((row) => row.key)

/** More than fits on a screen under a message. */
const LONG = 'line\n'.repeat(30)
const texts = (items: unknown[]) => (items as { text: string }[]).map((i) => i.text)
describe('the list', () => {
  test('shows channels, where to find more, and direct messages, with what is unread', async () => {
    const { host } = await open(world())
    expect(host.keys('conversations')).toEqual(['part channels', 'general', 'secret', 'browse', 'part directs', 'dm'])
    expect(host.items('conversations')[1]).toMatchObject({ title: 'general', counted: '1 for you', hasCount: true })
    expect(host.items('conversations')[3]).toMatchObject({ subtitle: '1 more to join' })
  })

  test('a muted conversation says nothing of what is new', async () => {
    const w = world()
    Object.assign(w.conversations[0], { muted: true, mentions: 0 })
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
    expect(host.prop('view-threads', 'a11yLabel')).toBe('Threads, 2 new')
    await host.press('view-threads')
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
    expect(host.keys('conversations')).toEqual(['part channels', 'theirs', 'browse'])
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
    await host.press('again')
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

  test('what follows a quote is not in it, but in code nothing is a quote', async () => {
    const w = world()
    w.messages = [message('a', 1, '> yours\n> too\nmine\n\n> again\n\n```\n> a\nb\n```')]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    const { text } = host.items('messages')[0] as { text: string }
    expect(text).toBe('> yours  \n> too  \n\nmine  \n\n> again  \n\n```\n> a\nb\n```')
  })

  test('what follows a list is not in it, but what is set in under an item is', async () => {
    const w = world()
    w.messages = [message('a', 1, '- one\n  more of it\n- two\nafter\n1. first\n> yours')]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    const { text } = host.items('messages')[0] as { text: string }
    expect(text).toBe('- one  \n  more of it  \n- two  \n\nafter  \n1. first  \n\n> yours  ')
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
    expect(did('message::send')).toEqual([
      { conversation: 'general', thread: null, text: 'olá, time', id: expect.any(String) },
    ])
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
    const { host, did, say } = await open(w, { confirm: () => true })
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    const menu = async (key: string) => {
      await host.itemPress('messages', key, { testTag: 'menu' })
      await host.tick(20)
    }
    await menu('b')
    await host.press('quick-🎉')
    expect(host.prop('menu-sheet', 'open')).toBe(false)
    expect(did('message::react')).toEqual([{ message: 'b', emoji: '🎉', on: true }])
    await menu('c')
    await host.press('menu-edit')
    expect(host.prop('menu-sheet', 'open')).toBe(false)
    expect(host.prop('message', 'value')).toBe('mine')
    await host.type('message', 'mine, better')
    await host.press('send')
    await host.tick(20)
    expect(did('message::edit')).toEqual([{ message: 'c', text: 'mine, better' }])
    await menu('c')
    await host.press('menu-delete')
    await host.tick(20)
    expect(did('message::delete')).toEqual([{ message: 'c' }])
    await menu('b')
    await host.press('menu-reply')
    await host.tick(20)
    await host.type('reply', 'in the thread')
    await host.press('send-reply')
    await host.tick(20)
    expect(did('message::send')).toEqual([
      { conversation: 'general', thread: 'b', text: 'in the thread', id: expect.any(String) },
    ])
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
    await host.itemEmit('messages', 'a', { testTag: 'photo' }, 'press', [1, 1])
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
    const said = (emoji: string) => (draws13 ? { text: emoji, count: '1' } : { text: `${emoji} 1`, count: '' })
    expect(host.items('messages')[0]).toMatchObject({
      reaction0: { on: true, ...said('🎉'), mine: false },
      reaction1: { on: true, ...said('👍'), mine: true },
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

  test('what an agent wrote for a person is marked, under the name of that person and with a face of its own', async () => {
    const w = world()
    w.messages = [message('a', 1, 'a summary', { agent: true })]
    const { host } = await open(w)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    expect(host.items('messages')[0]).toMatchObject({ name: 'Bia', tag: 'agent', isBot: true, isPerson: false })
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
    expect(host.prop('conversation', 'subtitle')).toBe('Away')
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
    await host.itemEmit('messages', 'a', { testTag: 'words' }, 'link', ['javascript:alert'])
    expect(host.opened).toEqual([])
    await host.itemEmit('messages', 'a', { testTag: 'words' }, 'link', ['https://iii.dev'])
    await host.tick(20)
    expect(host.opened).toHaveLength(1)
  })

  test('a channel is read before it is joined, and one that is closed says why', async () => {
    const w = world()
    w.conversations[3].blocked = 'Bia is not on the team any more.'
    w.channels = [channel('news')]
    const { host, did } = await open(w)
    await host.itemPress('conversations', 'browse')
    await host.tick(20)
    await host.itemPress('channels', 'news')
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

describe('what a message carries', () => {
  const ana = { name: 'ana', display_name: 'Ana' }
  const caio = { name: 'caio', display_name: 'Caio Lima' }
  const passed = {
    conversation: 'general',
    message: 'far',
    title: '#general' as string | null,
    person: caio,
    at: 1_797_900_000_000,
    note: 'This answers it:',
    text: 'We keep the **price**.',
    deleted: false,
    can_open: true,
  }
  const page = (n: number, url = `https://example.com/${n}`) => ({
    url,
    site: 'example.com',
    title: `Page ${n}`,
    text: 'What ships',
    image: null,
  })
  const general = async (w: ReturnType<typeof world>, ui = {}) => {
    const app = await open(w, ui)
    await app.host.itemPress('conversations', 'general')
    await app.host.tick(20)
    const menu = async (key: string) => {
      await app.host.itemPress('messages', key, { testTag: 'menu' })
      await app.host.tick(20)
    }
    return { ...app, w, menu }
  }

  test('all of it stands with its message', async () => {
    const w = world()
    w.people[1].status = { emoji: '🌴', text: 'Away', until: null }
    w.conversations[0].unread = 0
    w.messages = [
      message('a', 1, 'pinned', { pinned: ana, saved: true, reminder: 1_798_000_900_000 }),
      message('b', 2, 'Build passed', { person: ana, app: { name: 'Release notes', icon: '🚀' }, agent: true }),
      message('c', 3, 'heads *out*', { me: true }),
      message('d', 4, 'the one from today', { also: true, thread: 'z', about: 'Which **build**?' }),
      message('e', 5, '', { also: true, thread: 'y', about: '' }),
    ]
    const { host } = await general(w)
    const [a, b, c, d, e] = host.items('messages') as Record<string, unknown>[]
    expect(a).toMatchObject({ kind: 0, tag: 'Pinned by you', saved: true, hasRemind: true, status: '🌴' })
    expect(b).toMatchObject({ name: 'Release notes', status: '🚀', isBot: true, tag: 'app, for you' })
    expect(c).toMatchObject({ kind: 2, me: true, text: '_Bia heads *out*_', hasMenu: true })
    expect(d).toMatchObject({ kind: 0, also: 'answered in a thread: Which build?' })
    expect(e.also).toBe('answered in a thread: a message that was deleted')
    await host.itemPress('messages', 'd', { testTag: 'also' })
    await host.tick(20)
    expect(host.find('replies')).toBeTruthy()
  })

  test('a message that was passed on shows what was said, and opens there only for who can read it', async () => {
    const w = world()
    w.messages = [
      message('a', 1, passed.note, { forward: passed }),
      message('b', 2, '', { forward: { ...passed, title: null, note: '', can_open: false } }),
      message('c', 3, '', { forward: { ...passed, note: '', text: '', deleted: true } }),
    ]
    w.links = { far: { conversation: 'dm', message: 'far' } }
    const { host } = await general(w)
    const rows = host.items('messages') as Record<string, any>[]
    expect(rows[0]).toMatchObject({
      text: 'This answers it:  ',
      passed: { by: 'Caio Lima, in #general', brief: 'We keep the price.', isBrief: true },
    })
    expect(rows.find((r) => r.key === 'b')?.passed).toMatchObject({
      by: 'Caio Lima, in a private conversation',
      isLong: true,
    })
    expect(rows.find((r) => r.key === 'c')?.passed.text).toContain('deleted')
    await host.itemPress('messages', 'b', { testTag: 'passed' })
    await host.itemPress('messages', 'c', { testTag: 'passed' })
    await host.tick(20)
    expect(host.prop('conversation', 'title')).toBe('#general')
    await host.itemPress('messages', 'a', { testTag: 'passed' })
    await host.tick(20)
    expect(host.prop('conversation', 'title')).toBe('Bia')
  })

  test('a page behind a link opens in the browser, and its sender can take it away', async () => {
    const w = world()
    const previews = [page(1), page(2, 'javascript:alert(1)'), page(3)]
    w.messages = [message('a', 1, 'look', { person: ana, previews }), message('b', 2, 'look', { previews })]
    const { host, did } = await general(w)
    const rows = host.items('messages') as Record<string, any>[]
    expect(rows[0]).toMatchObject({ card0: { title: 'Page 1', mine: true }, card1: { title: 'Page 3' } })
    expect(rows[0].card2.on).toBe(false)
    expect(rows.at(-1)?.card0.mine).toBe(false)
    await host.itemPress('messages', 'a', { testTag: 'page-1' })
    await host.itemPress('messages', 'a', { testTag: 'drop-1' })
    await host.tick(20)
    expect(host.opened).toHaveLength(1)
    expect(JSON.stringify(host.opened)).toContain('https://example.com/3')
    expect(did('message::edit')).toEqual([{ message: 'a', previews: ['https://example.com/1', 'javascript:alert(1)'] }])
  })

  test('each day has a line over it, named by the worker, and who wrote is said again under it', async () => {
    const w = world()
    w.conversations[0].unread = 0
    const at = 1_798_000_000_000
    w.messages = [
      message('a', 1, 'late', { at: at - 60_000 }),
      message('b', 2, 'early', { at: at + 60_000 }),
      message('c', 3, 'and more', { at: at + 90_000 }),
    ]
    w.days = [
      { from: at - 86_400_000, to: at, label: 'Yesterday' },
      { from: at, to: at + 86_400_000, label: 'Today' },
    ]
    const { host } = await general(w)
    const rows = host.items('messages') as Record<string, unknown>[]
    expect(rows.map((r) => r.line || r.key)).toEqual(['Yesterday', 'a', 'Today', 'b', 'c'])
    expect(rows.map((r) => r.kind)).toEqual([3, 0, 3, 0, 1])
  })

  test('a link to a message says where it leads, never in code, and opens there', async () => {
    const w = world()
    const text = `see ${linkOf('far')} or \`${linkOf('far')}\` or ${linkOf('gone')}`
    w.messages = [message('a', 1, text), message('far', 2, 'that one'), message('z', 3, LONG)]
    w.links = { far: { message: 'far', person: caio, when: '9:41' } }
    const { host } = await general(w)
    const shown = (host.items('messages')[0] as { text: string }).text
    expect(shown).toContain(`see [#general, Caio Lima, 9:41](${linkOf('far')})`)
    expect(shown).toContain(`\`${linkOf('far')}\``)
    expect(shown).toContain(`[a message you cannot read](${linkOf('gone')})`)
    await host.itemEmit('messages', 'a', { testTag: 'words' }, 'link', [linkOf('gone')])
    await host.tick(20)
    expect(host.toasts.at(-1)?.text).toBe('This message is not in your chat.')
    await host.itemEmit('messages', 'a', { testTag: 'words' }, 'link', [linkOf('far')])
    await host.tick(20)
    expect(host.opened).toEqual([])
    // It begins there, for more follows than fits on a screen, and goes to the latest when asked.
    expect(host.keys('messages')).toEqual(['a', 'new', 'found', 'far', 'z'])
    expect(host.find('messages')?.props?.anchor).toBeUndefined()
    await host.press('to-latest')
    await host.tick(20)
    expect(host.keys('messages').at(-1)).toBe('z')
    expect(host.find('messages')?.props?.anchor).toBe('bottom')
    expect(host.findAll('to-latest')).toHaveLength(0)
  })

  /** 300 messages, opened at the 20th by a link in the last one. */
  const atOld = async () => {
    const w = world()
    w.messages = Array.from({ length: 300 }, (_, i) => message(`m${i + 1}`, i + 1, `n ${i + 1}`))
    w.messages[299] = message('m300', 300, linkOf('m20'))
    w.links = { m20: { message: 'm20' } }
    w.scrolled = true
    const opened = await general(w)
    await opened.host.itemEmit('messages', 'm300', { testTag: 'words' }, 'link', [linkOf('m20')])
    await opened.host.tick(20)
    return opened
  }

  test('opened at an older message, what follows it is there, and goes on to the last one', async () => {
    const { host, did, atEnd } = await atOld()
    expect(host.keys('messages').slice(0, 5)).toEqual(['m18', 'm19', 'found', 'm20', 'm21'])
    const before = did('conversation::read').length
    const last = () => host.keys('messages').at(-1)
    const ends = [last()]
    while (last() !== 'm300') {
      await atEnd()
      ends.push(last())
    }
    expect(ends).toEqual(['m69', 'm119', 'm169', 'm219', 'm269', 'm300'])
    // It is read when the person is at the end of it, where it is a list like any other.
    expect(did('conversation::read')).toHaveLength(before)
    expect(host.findAll('to-latest')).toHaveLength(1)
    await atEnd()
    expect(host.findAll('to-latest')).toHaveLength(0)
    expect(host.find('messages')?.props?.anchor).toBe('bottom')
    expect(did('conversation::read').at(-1)).toEqual({ conversation: 'general', seq: 300 })
  })

  test('opened at an older message, what was said before it is one press away, and so is the way back', async () => {
    const { host } = await atOld()
    await host.press('earlier')
    await host.tick(20)
    expect(host.keys('messages').slice(-2)).toEqual(['found', 'm20'])
    expect(host.find('messages')?.props?.anchor).toBe('bottom')
    expect(host.findAll('earlier')).toHaveLength(0)
    await host.press('later')
    await host.tick(20)
    expect(host.keys('messages').slice(0, 4)).toEqual(['m18', 'm19', 'found', 'm20'])
  })

  test('who reads on after an older message stays there when the app comes back', async () => {
    const { host, atEnd } = await atOld()
    await atEnd()
    await host.env({ visible: false })
    await host.env({ visible: true })
    await host.tick(50)
    expect([host.keys('messages')[0], host.keys('messages').at(-1)]).toEqual(['m18', 'm217'])
  })

  test('who scrolled up is told of what comes, which is not read before they see it', async () => {
    const { host, w, say, did, atEnd } = await general(world())
    const before = did('conversation::read').length
    w.scrolled = true
    await say({ type: 'messages', conversation: 'general', messages: [message('n', 4, 'below')], gone: [] })
    expect(host.findAll('to-latest')).toHaveLength(0)
    await host.tick(500)
    expect(host.findAll('to-latest')).toHaveLength(1)
    // The line stands over what they did not see.
    expect(host.keys('messages').slice(-2)).toEqual(['new', 'n'])
    expect(did('conversation::read')).toHaveLength(before)
    await atEnd()
    expect(host.findAll('to-latest')).toHaveLength(0)
    expect(did('conversation::read').at(-1)).toEqual({ conversation: 'general', seq: 4 })
    // Or they go there with the button, which asks the worker for nothing: all of it is here.
    await say({ type: 'messages', conversation: 'general', messages: [message('o', 5, 'more')], gone: [] })
    await host.tick(500)
    const list = host.find('messages')?.id
    await host.press('to-latest')
    await host.tick(20)
    expect(host.find('messages')?.id).not.toBe(list)
    expect(host.keys('messages').at(-1)).toBe('o')
    expect(host.findAll('to-latest')).toHaveLength(0)
    expect(did('conversation::read').at(-1)).toEqual({ conversation: 'general', seq: 5 })
  })

  test('who scrolled up and writes is taken to what they wrote', async () => {
    const { host, w, say } = await general(world())
    w.scrolled = true
    const list = host.find('messages')?.id
    const mine = message('mine', 0, 'here', { person: ana, mine: true, sending: 'waiting' as never })
    w.messages.push(mine)
    await say({ type: 'messages', conversation: 'general', messages: [mine], gone: [] })
    await host.tick(500)
    // The app opens a new list at its end.
    expect(host.find('messages')?.id).not.toBe(list)
    expect(host.keys('messages').at(-1)).toBe('mine')
    expect(host.findAll('to-latest')).toHaveLength(0)
  })

  test('also when it was sent before the page heard of it', async () => {
    const { host, w, say } = await general(world())
    w.scrolled = true
    const mine = message('mine', 4, 'here', { person: ana, mine: true })
    const event = { type: 'messages' as const, conversation: 'general', messages: [mine], gone: [] }
    const list = () => host.find('messages')?.id
    const before = list()
    w.sends = mine
    await host.type('message', 'here')
    await host.press('send')
    w.messages.push(mine)
    await say(event)
    await host.tick(500)
    expect(list()).not.toBe(before)
    expect(host.findAll('to-latest')).toHaveLength(0)
    // From another machine of theirs it is one like any other.
    const [again, there] = [list(), message('there', 5, 'there', { person: ana, mine: true })]
    await say({ ...event, messages: [there] })
    await host.tick(500)
    expect(list()).toBe(again)
    expect(host.findAll('to-latest')).toHaveLength(1)
    // It was sent after they were told of that one.
    w.sends = message('more', 6, 'more', { person: ana, mine: true })
    w.messages.push(there, w.sends)
    await host.type('message', 'more')
    await host.press('send')
    await host.tick(20)
    await say({ ...event, messages: [w.sends] })
    expect(host.keys('messages').at(-1)).toBe('more')
    expect(list()).not.toBe(again)
    expect(host.findAll('to-latest')).toHaveLength(0)
  })

  test('while it ends at an older message nothing is read, and what comes waits', async () => {
    const { host, w, say, did } = await atOld()
    await host.press('earlier')
    await host.tick(20)
    expect(host.keys('messages').at(-1)).toBe('m20')
    const before = did('conversation::read').length
    await say({ type: 'messages', conversation: 'general', messages: [message('n', 301, 'new')], gone: [] })
    expect(host.keys('messages').at(-1)).toBe('m20')
    expect(did('conversation::read')).toHaveLength(before)
    // What the person writes there they want to see.
    const mine = message('mine', 0, 'here', { person: ana, sending: 'waiting' as never })
    w.messages.push(message('n', 301, 'new'), mine)
    await say({ type: 'messages', conversation: 'general', messages: [mine], gone: [] })
    expect(host.keys('messages').at(-1)).toBe('mine')
  })

  test('an answer is opened in its thread, at its place', async () => {
    const w = world()
    w.messages = [
      message('a', 1, `see ${linkOf('r1')}`),
      message('r1', 2, 'one', { thread: 'a' }),
      message('r2', 3, LONG, { thread: 'a' }),
    ]
    w.links = { r1: { message: 'r1', thread: 'a' } }
    const { host } = await general(w)
    await host.itemEmit('messages', 'a', { testTag: 'words' }, 'link', [linkOf('r1')])
    await host.tick(20)
    expect(host.keys('replies')).toEqual(['a', 'found', 'r1', 'r2'])
    expect(host.findAll('earlier')).toHaveLength(0)
    await host.press('to-latest')
    await host.tick(20)
    expect(host.find('replies')?.props?.anchor).toBe('bottom')
  })

  test('of a short thread all of it is there, and the one that was looked for is told from the others', async () => {
    const w = world()
    w.messages = [
      message('a', 1, `see ${linkOf('r1')}`),
      message('r1', 2, 'one', { thread: 'a' }),
      message('r2', 3, 'two', { thread: 'a' }),
    ]
    w.links = { r1: { message: 'r1', thread: 'a' } }
    const { host, did } = await general(w)
    await host.itemEmit('messages', 'a', { testTag: 'words' }, 'link', [linkOf('r1')])
    await host.tick(20)
    expect(host.keys('replies')).toEqual(['a', 'found', 'r1', 'r2'])
    expect((host.items('replies')[1] as { line: string }).line).toBe('The message you opened')
    expect(host.findAll('to-latest')).toHaveLength(0)
    expect(did('thread::read')).toEqual([{ message: 'a' }])
  })

  test('what is done to oneself says so', async () => {
    const w = world()
    w.messages = [message('a', 1, '', { happened: 'added Ana and Caio Lima' })]
    const { host } = await general(w)
    expect(host.items('messages').at(-1)).toMatchObject({ name: 'Bia added you and Caio Lima' })
  })

  test('long code is cut until the person asks for all of it', async () => {
    const w = world()
    const code = (n: number) => Array.from({ length: n }, (_, i) => `line ${i + 1}`).join('\n')
    w.messages = [message('a', 1, `short:\n\`\`\`\n${code(20)}\n\`\`\`\nlong:\n\`\`\`\n${code(64)}\n\`\`\`\nend`)]
    const { host } = await general(w)
    const text = () => (host.items('messages')[0] as { text: string }).text
    expect(host.items('messages')[0]).toMatchObject({ fold: 'Show all 64 lines', hasFold: true })
    expect(text().match(/line 20/g)).toHaveLength(1)
    expect(text()).toMatch(/line 16\n…\n```\nend/)
    await host.itemPress('messages', 'a', { testTag: 'unfold' })
    expect(host.items('messages')[0]).toMatchObject({ hasFold: false })
    expect(text()).toContain('line 64')
  })

  test('so is long code that was passed on', async () => {
    const w = world()
    const code = Array.from({ length: 30 }, (_, i) => `line ${i + 1}`).join('\n')
    const from = { conversation: 'general', message: 'x', title: '#general', person: caio, at: 1 }
    const text = `\`\`\`\n${code}\n\`\`\``
    w.messages = [message('a', 1, '', { forward: { ...from, note: '', text, can_open: true, deleted: false } })]
    const { host } = await general(w)
    const there = () => (host.items('messages')[0] as { passed: { text: string } }).passed.text
    expect(host.items('messages')[0]).toMatchObject({ fold: 'Show all 30 lines', hasFold: true })
    expect(there()).not.toContain('line 30')
    await host.itemPress('messages', 'a', { testTag: 'unfold' })
    expect(there()).toContain('line 30')
  })

  test('who gave a reaction is told by a long press', async () => {
    const w = world()
    w.messages = [message('a', 1, 'done', { reactions: [{ emoji: '🎉', mine: true, people: [ana, caio] }] })]
    const { host } = await general(w)
    await host.itemEmit('messages', 'a', { testTag: 'reaction-0' }, 'longPress')
    expect(host.prop('given', 'open')).toBe(true)
    expect(host.findAll('giver').map((n) => n.props?.title)).toEqual(['You', 'Caio Lima'])
  })

  test('it is pinned and taken down, linked, and quoted into the field', async () => {
    const w = world()
    w.links = { b: { message: 'b' } }
    const { host, did, menu } = await general(w)
    await menu('b')
    await host.press('menu-pin')
    expect(did('message::pin')).toEqual([{ message: 'b', on: true }])
    await menu('b')
    await host.press('menu-link')
    await host.tick(20)
    expect(host.clipboard).toEqual([linkOf('b')])
    await host.type('message', 'I think')
    await menu('b')
    await host.press('menu-quote')
    await host.tick(20)
    expect(host.prop('message', 'value')).toBe(`I think\n\n> b\n${linkOf('b')}\n\n`)
  })

  test('a team whose server is older has no pins', async () => {
    const w = world()
    w.status = { ...w.status, can: { ...w.status.can, pins: false } }
    const { host, menu } = await general(w)
    await menu('b')
    expect(host.find('menu-quote')).toBeTruthy()
    expect(host.findAll('menu-pin')).toHaveLength(0)
  })

  test('of a message that was passed on only the note is edited, and it can be left empty', async () => {
    const w = world()
    w.messages = [message('a', 1, passed.note, { person: ana, forward: passed })]
    const { host, did, menu } = await general(w)
    await menu('a')
    await host.press('menu-edit')
    expect(host.prop('message', 'value')).toBe('This answers it:')
    await host.type('message', '')
    await host.press('send')
    await host.tick(20)
    expect(did('message::edit')).toEqual([{ message: 'a', text: '' }])
  })

  test('an answer goes to the channel, too, when asked, and only that one', async () => {
    const { host, did, menu } = await general(world())
    await menu('b')
    await host.press('menu-reply')
    await host.tick(20)
    expect(host.prop('also', 'text')).toBe('Also send to #general')
    await host.type('reply', 'for all')
    await host.toggle('also')
    await host.press('send-reply')
    await host.tick(20)
    await host.type('reply', 'for us')
    await host.press('send-reply')
    await host.tick(20)
    expect(did('message::send')).toEqual([
      { conversation: 'general', thread: 'b', text: 'for all', also: true, id: expect.any(String) },
      { conversation: 'general', thread: 'b', text: 'for us', id: expect.any(String) },
    ])
  })
})

describe('passing a message on', () => {
  const forward = async (w: ReturnType<typeof world>, from: string) => {
    const app = await open(w)
    await app.host.itemPress('conversations', from)
    await app.host.tick(20)
    await app.host.itemPress('messages', w.messages[0].id, { testTag: 'menu' })
    await app.host.tick(20)
    await app.host.press('menu-forward')
    await app.host.tick(20)
    return app
  }

  test('to people and channels, with a note', async () => {
    const w = world()
    w.people.push(person({ name: 'caio', display_name: 'Caio Lima' }))
    const { host, did } = await forward(w, 'general')
    expect(host.prop('forward-send', 'enabled')).toBe(false)
    expect(host.findAll('to-news')).toHaveLength(0)
    await host.press('to-dm')
    await host.type('forward-find', 'cai')
    // Those that were chosen stay in sight.
    expect(host.find('to-dm')).toBeTruthy()
    expect(host.findAll('to-secret')).toHaveLength(0)
    await host.press('to-@caio')
    await host.type('forward-note', ' look ')
    await host.press('forward-send')
    await host.tick(20)
    expect(did('message::forward')).toEqual([
      { message: 'a', to: ['dm', '@caio'], note: 'look', anyway: false, id: expect.stringMatching(/^[\da-f-]{36}$/) },
    ])
    expect(host.findAll('forward')).toHaveLength(0)
  })

  test('out of a private conversation into an open channel only after a warning', async () => {
    const w = world()
    w.messages = [message('s', 1, 'between us', { conversation: 'secret' })]
    const { host, did } = await forward(w, 'secret')
    expect(host.prop('forward-from', 'text')).toBe('in #secret, private')
    await host.press('to-dm')
    expect(host.findAll('everyone-reads')).toHaveLength(0)
    await host.press('to-general')
    expect(host.find('everyone-reads')).toBeTruthy()
    expect(host.prop('forward-send', 'text')).toBe('Forward anyway')
    await host.press('forward-send')
    await host.tick(20)
    expect(did('message::forward')[0]).toMatchObject({ to: ['dm', 'general'], anyway: true })
  })

  test('five at a time, and those that did not get it can be tried again', async () => {
    const w = world()
    for (let i = 0; i < 6; i++) w.people.push(person({ name: `p${i}`, display_name: `P ${i}` }))
    const { host, did } = await forward(w, 'general')
    for (let i = 0; i < 6; i++) await host.press(`to-@p${i}`)
    expect(host.toasts.at(-1)?.text).toBe('Five at most.')
    expect(host.prop('to-@p5', 'selected')).toBeFalsy()
    w.unsent = [{ to: '@p1', error: 'P 1 is not in the chat.' }]
    await host.press('forward-send')
    await host.tick(20)
    expect(host.toasts.at(-1)?.text).toBe('Not sent to P 1: P 1 is not in the chat.')
    w.unsent = []
    await host.press('forward-send')
    await host.tick(20)
    const [first, second] = did('message::forward')
    expect(second.to).toEqual(['@p1'])
    expect(second.id).toBe(first.id)
    expect(host.findAll('forward')).toHaveLength(0)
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

  test('a message found opens where it was said', async () => {
    const { host } = await open(world())
    await host.press('search')
    await host.tick(20)
    await host.type('query', 'line')
    await host.tick(300)
    expect(host.keys('hits')).toEqual(['b'])
    await host.itemPress('hits', 'b')
    await host.tick(20)
    expect(host.prop('conversation', 'title')).toBe('#general')
    expect(host.keys('messages')).toContain('b')
  })

  test('somebody is taken out of a channel, once it is confirmed', async () => {
    let yes = false
    const asked: unknown[] = []
    const confirm = (q: unknown) => {
      asked.push(q)
      return yes
    }
    const w = world()
    // Everybody is in the first one, and stays there.
    w.conversations[0].main = false
    const { host, did } = await open(w, { actionMenu: pick('Details'), confirm })
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    await host.press('conversation-menu')
    await host.tick(20)
    await host.select('tabs', 1)
    expect(host.prop('remove-ana', 'visible')).toBe(false)
    await host.press('remove-bia')
    await host.tick(20)
    expect(asked[0]).toMatchObject({
      title: 'Remove Bia from #general?',
      message: 'They can still read it, and join again.',
      destructive: true,
    })
    expect(did('conversation::remove')).toEqual([])
    yes = true
    await host.press('remove-bia')
    await host.tick(20)
    expect(did('conversation::remove')).toEqual([{ conversation: 'general', person: 'bia' }])
    // Pressing that opens nobody's page.
    expect(host.findAll('see-safety')).toHaveLength(0)
  })

  test('two people compare their number', async () => {
    const { host, did } = await open(world(), { actionMenu: pick('Details') })
    await host.itemPress('conversations', 'dm')
    await host.tick(20)
    await host.press('conversation-menu')
    await host.tick(20)
    await host.select('tabs', 1)
    await host.press('member-bia')
    await host.tick(20)
    await host.press('see-safety')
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
    const offered: string[][] = []
    const actionMenu = (menu: { actions: { label: string }[] }) => {
      offered.push(menu.actions.map((a) => a.label))
      return -1
    }
    const { host } = await open(waits(), { actionMenu })
    expect(host.keys('conversations')).toEqual(['part channels', 'general', 'browse', 'part locked', 'locked'])
    expect(host.items('conversations')[4]).toMatchObject({ title: '2 private conversations' })
    expect(host.prop('outside', 'headline')).toContain('AB12-CD34')
    expect(host.prop('new', 'visible')).toBe(false)
    // Nothing of the person is set from here, only how the list is.
    await host.press('me')
    await host.tick(20)
    expect(offered).toEqual([['Unread only', 'Recent first', 'By name']])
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
    const { host, did } = await open(w)
    expect(host.findAll('came-in')).toHaveLength(0)
    await host.itemPress('conversations', 'general')
    await host.tick(20)
    for (const key of ['b', 'c']) {
      await host.itemPress('messages', key, { testTag: 'menu' })
      await host.tick(20)
      for (const id of ['edit', 'delete', 'pin', 'quote', 'forward', 'save'])
        expect(host.findAll(`menu-${id}`)).toHaveLength(0)
      expect(host.findAll('quick-👍')).toHaveLength(0)
      expect(host.find('menu-copy')).toBeTruthy()
    }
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

test('a conversation is as wide as in the ADE, in the middle, and its cards are no wider than they need', async () => {
  const w = world()
  const page = { url: 'https://example.com/1', site: 'example.com', title: 'One', text: '', image: null }
  w.messages = [message('a', 1, 'look', { previews: [page] })]
  const { host } = await open(w)
  await host.env({ windowClass: 'wide' })
  await host.itemPress('conversations', 'general', { testTag: 'conversation-row' })
  await host.tick(20)
  const drawn = () => {
    const [card] = host.findAll('page-0', { templates: true })
    const [over, side] = host.prop('messages', 'contentPadding') as [number, number]
    // The ground of a message that is pointed at goes past its words.
    return [[over, side + (draws13 ? 12 : 0)], card?.props?.width ?? null]
  }
  // An older app does not say how wide it is: then as for a small window.
  expect(drawn()).toEqual([[14, 30], draws13 ? 400 : 395])
  await host.env({ width: 390, windowClass: 'compact' })
  expect(drawn()).toEqual([[14, 14], null])
  await host.env({ width: 720, windowClass: 'wide' })
  expect(drawn()).toEqual([[14, 30], draws13 ? 251 : 215])
  // 360 of the list and its line, and 760 in the middle of the rest.
  await host.env({ width: 1481 })
  expect(drawn()).toEqual([[14, 180], 400])
})
