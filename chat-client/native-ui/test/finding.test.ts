/** Search, Unreads, Activity, Later and the files of a conversation, with a worker that answers as the real one does. */
import { describe, expect, test } from 'vitest'
import type { ActivityItem, Filter, Hits, LaterItem, Message, SentItem, Unreads } from '../../ui/src/api'
import { message, open, person, world } from './fake'

const ana = { name: 'ana', display_name: 'Ana Souza' }
const bia = { name: 'bia', display_name: 'Bia Ramos' }
const caio = { name: 'caio', display_name: 'Caio Lima' }
type Menu = { actions: { label: string }[] }
/** Answers `actionMenu` with the action of this name, whatever its place. */
const choose = (label: string) => (menu: Menu) => menu.actions.findIndex((a) => a.label === label)
const _row = (host: { items: (tag: string) => unknown[] }, tag: string, key: string) =>
  (host.items(tag) as { key: string }[]).find((r) => r.key === key)

/** The views over the list, as they read. */
const views = (host: { findAll: (tag: string) => unknown[]; prop: (tag: string, name: string) => unknown }) =>
  ['unreads', 'threads', 'activity', 'later', 'sent'].flatMap((id) =>
    host.findAll(`view-${id}`).length > 0 ? [host.prop(`view-${id}`, 'a11yLabel')] : [],
  )

describe('over the list', () => {
  test('unread conversations, what is new in Activity and what is due in Later', async () => {
    const w = world()
    const counts = { activity: 3, due: 0 }
    const { host, say } = await open(
      w,
      {},
      {
        'conversation::list': () => ({ conversations: w.conversations, sections: [], ...counts }),
      },
    )
    expect(views(host)).toEqual(['Unreads, 1 new', 'Threads', 'Activity, 3 new', 'Later'])
    // A reminder is told once, and counted from then.
    counts.due = 1
    await say({ type: 'reminded', item: later('r', { text: 'Call the printer', reminder: 5, due: true }), sound: true })
    expect(views(host).at(-1)).toBe('Later, 1 due')
    expect(host.toasts.at(-1)?.text).toBe('Reminder. Call the printer')
    w.conversations[0].unread = 0
    await say({ type: 'lists' })
    expect(views(host)).toEqual(['Unreads', 'Threads', 'Activity, 3 new', 'Later, 1 due'])
  })

  test('a machine that was not let in has nothing of what the person keeps', async () => {
    const w = world()
    w.status = { ...w.status, stage: 'new_machine', pairing_code: 'AB12-CD34', locked: 2 }
    w.conversations[0].unread = 0
    const { host } = await open(w)
    expect(views(host)).toEqual([])
  })

  test('a reminder opens its message, one without a message opens Later', async () => {
    const w = world()
    const { host, say } = await open(
      w,
      { toast: () => true },
      { 'saved::list': () => ({ items: [], next: null, todo: 0, due: 0 }) },
    )
    const m = message('b', 2, 'line one', { person: caio })
    await say({
      type: 'reminded',
      item: later('b', { message: m, person: caio, conversation: 'general', title: 'general', kind: 'open' }),
      sound: true,
    })
    expect(host.toasts.at(-1)?.text).toBe('Reminder. Caio Lima, #general: line one')
    // It stands where it was said, with what is around it.
    expect(host.prop('conversation', 'title')).toBe('#general')
    expect(host.keys('messages')).toContain('b')
    await say({ type: 'reminded', item: later('r', { text: 'Call the printer' }), sound: true })
    expect(host.findAll('later-page')).toHaveLength(1)
  })

  test('reminders that are due at once are told one after another, and none while the app is away', async () => {
    const answers: ((open: boolean) => void)[] = []
    const { host, say } = await open(world(), { toast: () => new Promise<boolean>((done) => answers.push(done)) })
    const told = () => host.toasts.map((t) => t.text)
    const due = (id: string) =>
      say({ type: 'reminded', item: later(id, { text: id, reminder: 5, due: true }), sound: true })
    await due('one')
    await due('two')
    // A toast takes the place of the one before it: the second waits until the first is over.
    expect(told()).toEqual(['Reminder. one'])
    answers[0](false)
    await host.tick(20)
    expect(told()).toEqual(['Reminder. one', 'Reminder. two'])
    // One that no answer comes for does not hold the others back.
    await due('three')
    await host.tick(10_100)
    expect(told().at(-1)).toBe('Reminder. three')
    answers[2](false)
    await host.tick(20)

    await host.env({ visible: false })
    await due('four')
    await due('five')
    expect(told()).toHaveLength(3)
    await host.env({ visible: true })
    await host.tick(20)
    expect(told().slice(3)).toEqual(['2 reminders are due.'])
  })
})

/** As the worker reads a query: the filters it knows, with where they stand. */
function filtersOf(query: string): Filter[] {
  return [...query.matchAll(/(from|has|after):("[^"]*"|Bia Ramos\b|\S+)/g)].map((found) => ({
    is: found[1] as Filter['is'],
    text: found[0],
    label: /^"?@?bia/i.test(found[2]) ? 'Bia' : found[2],
    says: found[1] === 'from' ? 'from Bia' : 'with a file',
    start: found.index,
    end: found.index + found[0].length,
    problem: /^@(zoe|b)$/.test(found[2]) ? `Nobody on the team is called “${found[2].slice(1)}”.` : null,
  }))
}

describe('the search', () => {
  const found = (m: Message[], more: Partial<Hits> = {}) => ({
    'message::search': (p: { query: string; before?: string }): Hits => ({
      hits: (p.before ? [message('z', 9, 'the last launch')] : m).map((one) => ({
        message: one,
        title: 'general',
        kind: 'open',
      })),
      next: p.before || m.length === 0 ? null : 'more',
      total: p.before ? null : m.length,
      filters: filtersOf(p.query),
      incomplete: true,
      ...more,
    }),
  })
  const begin = async (answers = found([message('a', 1, 'the launch is on')])) => {
    const w = world()
    w.people = [person(ana), person(bia), person(caio, { in_chat: false })]
    const all = await open(w, {}, answers)
    await all.host.press('search')
    await all.host.tick(20)
    const asked = () => all.did('message::search').map((p) => p.query)
    return { ...all, w, asked }
  }

  test('typed filters become chips once the next word begins, and one line is asked', async () => {
    const { host, asked } = await begin()
    await host.type('query', 'launch from:@bia')
    await host.tick(300)
    expect(asked()).toEqual(['launch from:@bia'])
    // It may go on: `from:@bianca`.
    expect(host.prop('query', 'value')).toBe('launch from:@bia')
    expect(host.prop('chip from:@bia', 'text')).toBe('From: Bia')
    await host.type('query', 'launch from:@bia ')
    await host.tick(300)
    await host.type('query', 'launch from:@bia n')
    await host.tick(300)
    expect(host.prop('query', 'value')).toBe('launch n')
    expect(asked().at(-1)).toBe('from:@bia launch n')
    await host.press('chip from:@bia')
    await host.tick(300)
    expect(asked().at(-1)).toBe('launch n')
    expect(host.findAll('chip from')).toHaveLength(1)
  })

  test('a name of two words is one chip, and half of a name says whose it can be', async () => {
    const { host, asked } = await begin(found([]))
    for (const text of ['from:Bia', 'from:Bia ', 'from:Bia Ram', 'from:Bia Ramos']) {
      await host.type('query', text)
      await host.tick(300)
      expect(host.prop('query', 'value')).toBe(text)
    }
    await host.type('query', 'from:Bia Ramos p')
    await host.tick(300)
    expect(host.prop('query', 'value')).toBe('p')
    expect(asked().at(-1)).toBe('from:"Bia Ramos" p')
    await host.type('query', 'from:@b')
    await host.tick(300)
    expect(host.prop('nothing', 'title')).toBe('Go on with the name')
    expect(host.prop('nothing', 'description')).toBe('Bia Ramos')
  })

  test('one of a few words is a chip as soon as it is whole', async () => {
    const { host, asked } = await begin()
    await host.type('query', 'has:fil')
    await host.tick(300)
    expect(host.prop('query', 'value')).toBe('has:fil')
    await host.type('query', 'has:file')
    await host.tick(300)
    expect([host.prop('query', 'value'), host.prop('chip has:file', 'text')]).toEqual(['', 'Has: file'])
    expect(asked().at(-1)).toBe('has:file')
  })

  test('a chip is chosen in a sheet, whatever the words are', async () => {
    const { host, asked } = await begin()
    await host.type('query', '"the launch')
    await host.tick(300)
    await host.press('chip from')
    await host.type('find-choice', 'BI')
    expect(host.findAll('choose from:@ana')).toHaveLength(0)
    await host.press('choose from:@bia')
    await host.tick(20)
    expect(host.prop('choose', 'open')).toBe(false)
    await host.press('chip has')
    await host.press('choose has:file')
    await host.press('chip date')
    await host.press('choose after:7d')
    await host.tick(300)
    expect(asked().at(-1)).toBe('from:@bia has:file after:7d "the launch')
  })

  test('more of them, and what this machine does not have', async () => {
    const { host, did } = await begin()
    await host.type('query', 'launch')
    await host.tick(300)
    expect(host.items('hits')).toMatchObject([{ key: 'a', title: 'the launch is on', subtitle: 'Bia · #general' }])
    expect(host.prop('tabs', 'options')).toEqual(['Messages 1', 'Files', 'People'])
    await host.press('show-more')
    await host.tick(20)
    expect(host.keys('hits')).toEqual(['a', 'z'])
    expect(did('message::search').at(-1)).toMatchObject({ before: 'more' })
    expect(host.prop('incomplete', 'visible')).toBe(true)
  })

  test('nothing found says for what, and the filters can go', async () => {
    const { host, asked } = await begin(found([]))
    await host.type('query', 'refund from:@bia has:file')
    await host.tick(300)
    expect(host.prop('nothing', 'description')).toBe('Nothing for “refund” from Bia, with a file.')
    await host.press('clear-filters')
    await host.tick(300)
    expect(asked().at(-1)).toBe('refund')
    expect(host.findAll('clear-filters')).toHaveLength(0)
    await host.type('query', 'from:@zoe x')
    await host.tick(300)
    expect(host.prop('nothing', 'description')).toBe('Nobody on the team is called “zoe”.')
    // It stays in the field, to be written another way.
    expect(host.prop('query', 'value')).toBe('from:@zoe x')
  })

  test('it goes to conversations and people, without accents, and people are a tab', async () => {
    const { host, did, w } = await begin()
    w.conversations[2].title = 'Reunião'
    await host.type('query', 'BIA')
    await host.tick(300)
    expect(host.findAll('go dm')).toHaveLength(1)
    await host.select('tabs', 2)
    expect(host.keys('hits')).toEqual(['bia'])
    await host.itemPress('hits', 'bia')
    await host.tick(20)
    expect(did('conversation::open-direct')).toEqual([{ people: ['bia'] }])
    expect(host.prop('conversation', 'title')).toBe('Bia')
  })

  test('the last searches come back with their filters', async () => {
    const { host, asked } = await begin()
    await host.type('query', 'launch from:@bia')
    await host.tick(300)
    await host.itemPress('hits', 'a')
    await host.tick(20)
    await host.back()
    await host.type('query', '')
    await host.tick(300)
    await host.press('last launch from:@bia')
    await host.tick(300)
    expect(asked().at(-1)).toBe('from:@bia launch')
    expect(host.prop('chip from:@bia', 'text')).toBe('From: Bia')
  })
})

const happened = (id: string, at: number, more: Partial<ActivityItem> = {}): ActivityItem => ({
  kind: 'mention',
  message: message(id, at, `@ana about ${id}`),
  title: 'general',
  conversation_kind: 'open',
  at,
  new: false,
  people: [bia],
  emoji: [],
  word: null,
  own_thread: false,
  ...more,
})

describe('activity', () => {
  test('what is new stands first until the page closes, and is seen at once', async () => {
    let items = [
      happened('c', 9, { new: true, kind: 'reaction', emoji: ['🎉'], people: [bia, caio] }),
      happened('a', 1),
    ]
    const w = world()
    const counts = { activity: 1 }
    const { host, did, say } = await open(
      w,
      {},
      {
        'activity::list': () => ({ items, next: null, new: items.filter((it) => it.new).length }),
        'activity::seen': () => ({ ok: true }),
        'conversation::list': () => ({ conversations: w.conversations, sections: [], ...counts }),
      },
    )
    await host.press('view-activity')
    await host.tick(20)
    expect(host.keys('activity')).toEqual(['part New', 'reaction c', 'part Earlier', 'said a'])
    expect(host.items('activity')[1]).toMatchObject({
      title: '@Ana about c',
      subtitle: 'Bia and Caio reacted 🎉 in #general',
    })
    expect(did('activity::seen')).toHaveLength(1)
    items = items.map((it) => ({ ...it, new: false }))
    counts.activity = 0
    await say({ type: 'personal', keys: ['activity_seen'] })
    expect(did('activity::list')).toHaveLength(1)
    items = [happened('d', 12, { new: true }), ...items]
    counts.activity = 1
    await say({ type: 'lists' })
    expect(host.keys('activity')).toEqual(['part New', 'said d', 'reaction c', 'part Earlier', 'said a'])
    expect(did('activity::seen')).toHaveLength(2)
    await host.select('tabs', 1)
    await host.tick(20)
    expect(did('activity::list').at(-1)).toMatchObject({ which: 'mentions' })
  })

  test('there is nothing, it can not be read, and it can again', async () => {
    const w = world()
    w.failing['activity::list'] = 'the store is busy'
    const { host } = await open(w, {}, { 'activity::list': () => ({ items: [], next: null, new: 0 }) })
    await host.press('view-activity')
    await host.tick(20)
    expect(host.prop('not-read', 'description')).toBe('The store is busy')
    w.failing = {}
    await host.press('again')
    await host.tick(20)
    expect(host.prop('nothing', 'title')).toBe('Nothing yet')
    expect(host.prop('nothing', 'description')).toBe(
      'When somebody names you, answers in your threads, reacts to what you wrote or writes one of your keywords, it stands here.',
    )
  })
})

function later(id: string, more: Partial<LaterItem> = {}): LaterItem {
  return {
    id,
    message: null,
    gone: null,
    person: null,
    conversation: null,
    title: null,
    kind: null,
    text: null,
    saved: null,
    reminder: null,
    due: false,
    done: false,
    says: '',
    ...more,
  }
}

const sentOf = (name: string, more: Partial<SentItem> = {}): SentItem => ({
  kind: 'documents',
  name,
  message: `m-${name}`,
  conversation: 'general',
  thread: null,
  title: 'general',
  conversation_kind: 'open',
  person: bia,
  at: 5,
  file: { id: `f-${name}`, name, mime: 'application/pdf', size: 214 * 1024, width: null, height: null },
  url: null,
  host: null,
  ...more,
})
const picture = sentOf('page.png', {
  kind: 'images',
  file: { id: 'p', name: 'page.png', mime: 'image/png', size: 2048, width: 10, height: 10 },
})
const link = sentOf('The plan', { kind: 'links', file: null, url: 'https://example.com/plan', host: 'example.com' })
const trap = sentOf('A trap', { kind: 'links', file: null, url: 'javascript:alert(1)', host: null })

describe('files and links', () => {
  const rows = [
    { title: 'page.png', subtitle: '2 KB · Bia Ramos', hasPicture: true, hasTile: false },
    { title: 'text.pdf', subtitle: '214 KB · Bia Ramos', hasPicture: false, icon: 'file-text' },
    { title: 'The plan', subtitle: 'example.com · Bia Ramos', icon: 'link' },
    { title: 'A trap' },
  ]
  const answers = {
    'file::list': () => ({ files: [picture, sentOf('text.pdf'), link, trap], next: null, total: 4 }),
  }

  test('of a search: looked at, opened, and found where they were sent', async () => {
    const opened: string[] = []
    const ui = {
      openUrl: (url: string) => opened.push(url) > 0,
      actionMenu: choose('Go to the message'),
    }
    const { host } = await open(world(), ui, answers)
    await host.press('search')
    await host.type('query', 'page')
    await host.tick(300)
    expect(host.prop('tabs', 'options')).toEqual(['Messages', 'Files 4', 'People'])
    await host.select('tabs', 1)
    expect(host.items('hits')).toMatchObject(rows)
    await host.itemPress('hits', 'm-The plan https://example.com/plan')
    await host.itemPress('hits', 'm-A trap javascript:alert(1)')
    expect(opened).toEqual(['https://example.com/plan'])
    await host.itemPress('hits', 'm-page.png p')
    await host.tick(20)
    expect(host.prop('picture', 'title')).toBe('page.png')
    await host.back()
    await host.itemLongPress('hits', 'm-text.pdf f-text.pdf')
    await host.tick(20)
    expect(host.prop('conversation', 'title')).toBe('#general')
  })

  test('of a conversation: by kind and by name', async () => {
    const { host, did, say } = await open(world(), {}, answers)
    await host.mount('details', { conversation: 'general', tab: 'files' })
    await host.tick(20)
    expect(host.items('files')).toMatchObject(rows)
    await host.press('kind Images')
    await host.type('find-file', 'pa')
    await host.tick(300)
    expect(did('file::list').at(-1)).toMatchObject({ conversation: 'general', kind: 'images', query: 'pa' })
    const asked = did('file::list').length
    await say({ type: 'messages', conversation: 'general', messages: [message('q', 8, 'only words')], gone: [] })
    expect(did('file::list')).toHaveLength(asked)
    await say({ type: 'messages', conversation: 'general', messages: [message('r', 9, 'https://a.b')], gone: [] })
    expect(did('file::list')).toHaveLength(asked + 1)
  })
})

describe('later', () => {
  const inGeneral = { conversation: 'general', title: 'general', kind: 'open' as const }
  const items = [
    later('r', { text: 'Send Caio the numbers', reminder: 5, due: true, says: 'Due 14:00' }),
    later('b', { ...inGeneral, message: message('b', 2, 'line one'), person: bia, saved: 3, says: 'Saved today' }),
    later('x', { ...inGeneral, gone: 'deleted', person: caio, saved: 2, says: 'Saved yesterday' }),
  ]
  const begin = async (ui: Record<string, unknown> = {}, rows = items) => {
    const all = await open(world(), ui, {
      'saved::list': (p) => ({ items: p.done ? [] : rows, next: null, todo: rows.length, due: 1 }),
      'saved::set': () => ({ ok: true }),
      'reminder::done': () => ({ ok: true }),
      'reminder::add': () => ({ id: 'r' }),
      'when::choices': () => ({
        choices: [{ label: 'In 1 hour', moment: { at: 77, local: '', words: 'today at 15:20' } }],
        start: { at: 1, local: '2027-01-14T09:00', words: '' },
        soonest: { at: 1, local: '2027-01-13T09:00', words: '' },
      }),
      'when::read': (p) => ({ at: 99, local: p.local, words: 'tomorrow at 9:00', passed: false }),
    })
    await all.host.press('view-later')
    await all.host.tick(20)
    return all
  }

  test('what is due stands first, and each says what it is', async () => {
    const { host } = await begin()
    expect(host.items('later')).toMatchObject([
      { key: 'part Due' },
      { title: 'Send Caio the numbers', subtitle: 'Due 14:00 · Reminder to yourself', icon: 'timer' },
      { key: 'part Next' },
      { title: 'line one', subtitle: 'Saved today · Bia, #general', who: 'Bia Ramos' },
      { title: 'This message was deleted', subtitle: 'Saved yesterday · Caio, #general' },
    ])
    const [, due, , next] = host.items('later') as { subtitleTone: number }[]
    expect(due.subtitleTone).not.toBe(next.subtitleTone)
    expect(host.prop('tabs', 'options')).toEqual(['To do 3', 'Done'])
    // Nothing is left of it to open.
    await host.itemPress('later', 'x')
    expect(host.findAll('thread')).toHaveLength(0)
    await host.itemPress('later', 'b')
    await host.tick(20)
    expect(host.keys('messages')).toContain('b')
    await host.back()
    expect(host.items('later')).toHaveLength(5)
  })

  test('done and removed can be taken back', async () => {
    const { host, did } = await begin({ toast: () => true, actionMenu: choose('Remove') })
    await host.itemPress('later', 'r', { label: 'Done' })
    await host.tick(20)
    expect(did('reminder::done')).toEqual([
      { id: 'r', done: true },
      { id: 'r', done: false },
    ])
    await host.itemLongPress('later', 'b')
    await host.tick(20)
    expect(did('saved::set')).toEqual([
      { message: 'b', on: false },
      { message: 'b', on: true, at: 3 },
    ])
  })

  test('a reminder is set at once, or for any time, and undone as it was', async () => {
    const { host, did } = await begin({ toast: () => true, actionMenu: choose('Remind me…') })
    await host.itemLongPress('later', 'b')
    await host.tick(20)
    expect(host.prop('remind', 'open')).toBe(true)
    await host.press('when In 1 hour')
    await host.tick(20)
    expect(host.toasts.at(-1)?.text).toBe('You are reminded today at 15:20')
    expect(did('reminder::add')).toEqual([{ message: 'b', at: 77 }])
    expect(did('reminder::done')).toEqual([{ id: 'b', remove: true }])
    await host.itemLongPress('later', 'r')
    await host.tick(20)
    await host.press('when-pick')
    await host.tick(20)
    expect(host.prop('when-words', 'text')).toBe('You are reminded tomorrow at 9:00.')
    await host.press('when-choose')
    await host.tick(20)
    expect(did('reminder::add').slice(1)).toEqual([
      { id: 'r', text: 'Send Caio the numbers', at: 99 },
      { id: 'r', text: 'Send Caio the numbers', at: 5, back: true },
    ])
  })
})

describe('unreads', () => {
  const unread = (id: string, messages: Message[], more = 0) => {
    const w = world()
    const c = { ...w.conversations[0], id, title: id, unread: messages.length + more, seen: 0 }
    return { conversation: c, messages, more, last: messages.at(-1)?.seq ?? 0 }
  }
  const many = Array.from({ length: 12 }, (_, i) => message(`n${i}`, i + 1, `text ${i}`, { conversation: 'news' }))

  test('each conversation with its messages, marked one by one or all at once, and back', async () => {
    const w = world()
    let answer: Unreads = {
      conversations: [unread('general', [message('a', 1, 'first', { thread: 'q' })]), unread('news', many)],
      more: 0,
      messages: 13,
    }
    const taps = [false, true]
    const { host, did, say } = await open(
      w,
      { toast: () => taps.shift() },
      {
        'unread::list': () => answer,
        'unread::mark': (p) => ({ before: p.marks.map((m: { conversation: string }) => ({ ...m, seq: 0 })) }),
      },
    )
    await host.press('view-unreads')
    await host.tick(20)
    expect(host.prop('unreads-page', 'subtitle')).toBe('13 new messages in 2 conversations')
    expect(host.keys('unreads').slice(0, 3)).toEqual(['general', 'general a', 'news'])
    expect(host.items('unreads')[1]).toMatchObject({ title: 'first', subtitle: 'Bia · answered in a thread' })
    expect(host.items('unreads').at(-1)).toMatchObject({ title: 'Show all 12' })
    await host.itemPress('unreads', 'all news')
    await host.tick(20)
    expect(host.keys('unreads')).toHaveLength(3 + 12)
    // It folds, and what comes meanwhile does not move it.
    await host.itemPress('unreads', 'news')
    expect(host.keys('unreads')).toHaveLength(3)
    await host.press('mark-all')
    await host.tick(20)
    expect(did('unread::mark')).toEqual([
      {
        marks: [
          { conversation: 'general', seq: 1 },
          { conversation: 'news', seq: 12 },
        ],
      },
    ])
    expect(host.toasts.at(-1)?.text).toBe('13 messages marked as read')
    const back = answer
    answer = { conversations: [], more: 0, messages: 0 }
    w.conversations[0].unread = 0
    await say({ type: 'lists' })
    expect(host.items('unreads')).toMatchObject([
      { key: 'general', unread: false, expanded: false },
      { key: 'news', unread: false, expanded: false },
    ])
    expect(host.prop('mark-all', 'visible')).toBe(false)
    // Read, they can still be looked at.
    await host.itemPress('unreads', 'general')
    expect(host.keys('unreads')).toEqual(['general', 'general a', 'news'])
    answer = back
    w.conversations[0].unread = 2
    await say({ type: 'lists' })
    await host.press('mark-all')
    await host.tick(20)
    expect(did('unread::mark').at(-1)).toEqual({
      marks: [
        { conversation: 'general', seq: 0 },
        { conversation: 'news', seq: 0 },
      ],
    })
    expect(host.prop('unreads-page', 'subtitle')).toBe('13 new messages in 2 conversations')
  })

  test('nothing unread', async () => {
    const { host } = await open(world(), {}, { 'unread::list': () => ({ conversations: [], more: 0, messages: 0 }) })
    await host.press('view-unreads')
    await host.tick(20)
    expect(host.prop('nothing', 'title')).toBe('Nothing unread')
  })
})
