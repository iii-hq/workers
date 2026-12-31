/** The list as the person arranged it, the menu of a conversation, its details, its bookmarks, and channels to find. */
import { describe, expect, test } from 'vitest'
import type { Bookmark } from '../../ui/src/api'
import { channel, open, person, pick, talk, world } from './fake'

type Menu = { title?: string; actions: { label: string; checked?: boolean }[] }

const said = (text: string, at: number) => ({
  last: { person: { name: 'bia', display_name: 'Bia' }, mine: false, text, at },
  at,
})
/** One with a star, one in a section, and others. */
function arranged() {
  const w = world()
  w.sections = [
    { id: 's1', name: 'Release', order: 0 },
    { id: 's2', name: 'Férias', order: 1 },
  ]
  w.conversations = [
    talk('general', 'open', 'general', { at: 5 }),
    talk('launch', 'open', 'launch', { starred: true, section: 's1' }),
    talk('qa', 'open', 'qa', { section: 's1', unread: 1, at: 4 }),
    talk('agua', 'open', 'água', { at: 9 }),
    talk('zebra', 'open', 'zebra', { at: 7 }),
    talk('dm', 'direct', 'Bia', said('hi', 8)),
  ]
  return w
}
const RECENT = ['agua', 'zebra', 'general']

describe('the list as the person arranged it', () => {
  test('a conversation stands in one part, and an empty section takes no room', async () => {
    const { host } = await open(arranged())
    expect(host.keys('conversations')).toEqual([
      ...['part starred', 'launch', 'part s1', 'qa', 'part channels', ...RECENT, 'browse', 'part directs', 'dm'],
    ])
  })

  test('a press on a part folds it, what is new in it stays, and this device keeps it', async () => {
    const w = arranged()
    w.conversations.push(talk('notes', 'open', 'notes', { section: 's1', at: 1 }))
    const { host } = await open(w)
    await host.itemEmit('conversations', 'part s1', { type: 'Text' }, 'press')
    await host.itemEmit('conversations', 'part channels', { type: 'Text' }, 'press')
    expect(host.keys('conversations')).toEqual([
      ...['part starred', 'launch', 'part s1', 'qa', 'part channels', 'part directs', 'dm'],
    ])
    expect(host.storage.get('list')).toMatchObject({ folded: ['s1', 'channels'] })
    const again = await open(w, {}, {}, { list: { show: 'all', sort: 'name', folded: ['s1'] } })
    expect(again.host.keys('conversations')).toEqual([
      ...['part starred', 'launch', 'part s1', 'qa', 'part channels', 'agua', 'general', 'zebra', 'browse'],
      ...['part directs', 'dm'],
    ])
  })

  test('nonsense that was kept is as nothing', async () => {
    const { host } = await open(arranged(), {}, {}, { list: { show: 7, folded: 'x' } })
    expect(host.keys('conversations')).toContain('zebra')
  })

  test('unread only: what was read stays until one goes elsewhere, and a chip takes it off', async () => {
    const w = arranged()
    const menus: Menu[] = []
    const actionMenu = (menu: Menu) => {
      menus.push(menu)
      return menu.actions.findIndex((a) => a.label === 'Unread only')
    }
    const { host, say } = await open(w, { actionMenu })
    await host.press('list-options')
    await host.tick(20)
    expect(menus[0].actions.filter((a) => a.checked).map((a) => a.label)).toEqual(['All conversations', 'Recent first'])
    expect(host.keys('conversations')).toEqual(['part s1', 'qa'])
    await host.itemPress('conversations', 'qa')
    await host.tick(20)
    w.conversations[2].unread = 0
    await say({ type: 'personal', keys: ['read:qa'] })
    await say({ type: 'lists' })
    expect(host.keys('conversations')).toEqual(['part s1', 'qa'])
    await host.emit('split', 'dismiss')
    expect(host.keys('conversations')).toEqual([])
    expect(host.find('nothing-unread')).toBeTruthy()
    await host.press('unread-only')
    expect(host.keys('conversations')).toContain('general')
  })

  test('a person is shown with their status, whether they are here, and that their notices wait', async () => {
    const w = arranged()
    w.people[1] = person({ name: 'bia', display_name: 'Bia' }, {
      active_now: true,
      paused: true,
      status: { emoji: '🌴', text: 'Away', until: null },
    } as never)
    w.conversations[5].draft = true
    const { host } = await open(w)
    expect(host.items('conversations').at(-1)).toMatchObject({ title: 'Bia  🌴', paused: true, draft: true })
    const { active } = host.items('conversations').at(-1) as { active: unknown }
    expect(active).not.toBeNull()
  })
})

describe('the menu of a conversation', () => {
  const labels = async (key: string, change: (w: ReturnType<typeof arranged>) => void = () => {}) => {
    const w = arranged()
    change(w)
    let menu: Menu | undefined
    const { host } = await open(w, {
      actionMenu: (m: Menu) => {
        menu = m
        return -1
      },
    })
    await host.itemLongPress('conversations', key)
    await host.tick(20)
    return menu?.actions.map((a) => a.label)
  }

  test('has what fits: of a channel, of one with a star, of the one everyone is in, of a direct message', async () => {
    const own = ['Star', 'Move to section…', 'Notifications…', 'Copy link']
    expect(await labels('qa')).toEqual(['Mark as read', ...own, 'Leave'])
    expect(await labels('launch')).toEqual(['Remove star', ...own.slice(1), 'Leave'])
    expect(await labels('general')).toEqual(own)
    expect(await labels('dm')).toEqual(own)
    const offline = (w: ReturnType<typeof arranged>) => {
      w.status = { ...w.status, online: false }
    }
    expect(await labels('zebra', offline)).toEqual(own)
  })

  test('marks as read, and gives a star', async () => {
    const { host, did } = await open(arranged(), { actionMenu: pick('Mark as read', 'Star') })
    await host.itemLongPress('conversations', 'qa')
    await host.tick(20)
    await host.itemLongPress('conversations', 'qa')
    await host.tick(20)
    expect(did('conversation::read')).toEqual([{ conversation: 'qa' }])
    expect(did('conversation::star')).toEqual([{ conversation: 'qa', starred: true }])
  })

  test('moves to a section, back to Channels, and to a new one', async () => {
    const w = arranged()
    const move = 'Move to section…'
    const { host, did } = await open(w, { actionMenu: pick(move, move, move) })
    const ask = async () => {
      await host.itemLongPress('conversations', 'qa')
      await host.tick(20)
    }
    await ask()
    expect(host.prop('section-sheet', 'title')).toBe('Move #qa to')
    await host.press('to-s2')
    await host.tick(20)
    expect(host.prop('section-sheet', 'open')).toBe(false)
    await ask()
    await host.press('to-none')
    await host.tick(20)
    await ask()
    await host.press('new-section')
    expect(host.prop('section-sheet', 'title')).toBe('New section')
    expect(host.prop('save-section', 'enabled')).toBe(false)
    await host.type('section-name', ' Clientes ')
    w.failing['section::set'] = 'There is a section called Clientes already.'
    await host.press('save-section')
    await host.tick(20)
    expect(host.prop('section-sheet', 'open')).toBe(true)
    expect(host.toasts.at(-1)).toMatchObject({ text: 'There is a section called Clientes already.' })
    w.failing = {}
    await host.press('save-section')
    await host.tick(20)
    expect(host.prop('section-sheet', 'open')).toBe(false)
    const made = { name: 'Clientes', add: ['qa'] }
    expect(did('section::set')).toEqual([{ id: 's2', add: ['qa'] }, { take: ['qa'] }, made, made])
  })

  test('chooses what one is told of, and mutes', async () => {
    const { host, did } = await open(arranged(), { actionMenu: pick('Notifications…') })
    await host.itemLongPress('conversations', 'qa')
    await host.tick(20)
    expect(host.prop('level-default', 'title')).toBe('Default (Mentions)')
    await host.press('level-nothing')
    await host.press('level-default')
    await host.toggle('mute')
    expect(did('conversation::notify')).toEqual([
      { conversation: 'qa', level: 'nothing' },
      { conversation: 'qa', level: null },
    ])
    expect(did('conversation::mute')).toEqual([{ conversation: 'qa', muted: true }])
  })

  test('the last one in a private channel is told what leaving does', async () => {
    const w = arranged()
    const alone = [{ name: 'ana', display_name: 'Ana' }]
    w.conversations.push(talk('mine', 'private', 'mine', { people: alone }))
    const asked: { title: string }[] = []
    const confirm = (q: { title: string }) => asked.push(q) > 0
    const { host, did } = await open(w, { actionMenu: pick('Leave'), confirm })
    await host.itemLongPress('conversations', 'mine')
    await host.tick(20)
    expect(asked[0].title).toBe('Leave #mine for good?')
    expect(did('conversation::leave')).toEqual([{ conversation: 'mine' }])
  })

  test('of a section: another name, another place, or none at all', async () => {
    const w = arranged()
    w.conversations.push(talk('ferias', 'open', 'viagens', { section: 's2' }))
    const { host, did } = await open(w, { actionMenu: pick('Move up', 'Rename…', 'Delete') })
    const hold = async () => {
      await host.itemEmit('conversations', 'part s2', { type: 'Text' }, 'longPress')
      await host.tick(20)
    }
    await hold()
    await hold()
    expect(host.prop('section-name', 'value')).toBe('Férias')
    await host.type('section-name', 'Folga')
    await host.press('save-section')
    await host.tick(20)
    await hold()
    expect(did('section::set')).toEqual([
      { id: 's2', place: 0 },
      { id: 's2', name: 'Folga' },
    ])
    expect(did('section::remove')).toEqual([{ id: 's2' }])
    // The parts that are nobody's own have no menu.
    await host.itemEmit('conversations', 'part channels', { type: 'Text' }, 'longPress')
    expect(host.menus).toHaveLength(3)
  })
})

describe('the details of a conversation', () => {
  const details = async (w: ReturnType<typeof arranged>, key: string, ui: Record<string, unknown> = {}) => {
    const opened = await open(w, { actionMenu: pick('Details'), ...ui })
    await opened.host.itemPress('conversations', key)
    await opened.host.tick(20)
    await opened.host.press('conversation-menu')
    await opened.host.tick(20)
    return opened
  }

  test('say what a channel is for, who reads it, and change it', async () => {
    const w = arranged()
    w.conversations[2].topic = 'What broke'
    const { host, did } = await details(w, 'qa', { prompt: () => 'What broke, and why' })
    expect(host.prop('details', 'subtitle')).toBe('#qa')
    expect(host.prop('topic-now', 'text')).toBe('What broke')
    expect(host.prop('who-reads', 'text')).toContain('Open:')
    await host.press('change-topic')
    await host.tick(20)
    expect(did('conversation::update')).toEqual([{ conversation: 'qa', topic: 'What broke, and why' }])
  })

  test('count the pins in their tab, and have none where the server takes none', async () => {
    const w = arranged()
    w.conversations[2].pins = 2
    expect((await details(w, 'qa')).host.prop('tabs', 'options')).toEqual(['About', 'People', 'Pins 2', 'Files'])
    w.conversations[2].pins = 0
    w.status.can.pins = false
    expect((await details(w, 'qa')).host.prop('tabs', 'options')).toEqual(['About', 'People', 'Files'])
  })

  test('archive and leave a channel, and the page goes with it', async () => {
    const { host, did } = await details(arranged(), 'qa', { confirm: () => true })
    await host.press('do-archive')
    await host.tick(20)
    expect(did('conversation::update')).toEqual([{ conversation: 'qa', archived: true }])
    await host.press('do-leave')
    await host.tick(20)
    expect(did('conversation::leave')).toEqual([{ conversation: 'qa' }])
    expect(host.findAll('details')).toHaveLength(0)
    expect(host.findAll('conversation')).toHaveLength(0)
  })

  test('of the channel everyone is in, and of a direct message, nothing to leave', async () => {
    for (const key of ['general', 'dm']) {
      const { host } = await details(arranged(), key)
      for (const gone of ['do-leave', 'do-archive']) expect(host.findAll(gone)).toHaveLength(0)
      expect(host.prop('new-bookmark', 'visible')).not.toBe(false)
    }
  })
})

describe('bookmarks', () => {
  const place = `http://localhost:3113/#/worker/chat-client/chat-client?context=${encodeURIComponent('{"conversation":"zebra"}')}`
  const three: Bookmark[] = [
    { title: 'A page with quite a long title here', url: 'https://docs.example.com/plan' },
    { title: 'Zebra', url: place },
    { title: 'Plan', url: 'iii://storage/files/plan.pdf' },
  ]
  const marked = async (ui: Record<string, unknown> = {}, bookmarks = three) => {
    const w = arranged()
    w.conversations[2].bookmarks = bookmarks
    w.links.zebra = { conversation: 'zebra', title: '#zebra' }
    const opened = await open(w, ui)
    await opened.host.itemPress('conversations', 'qa')
    await opened.host.tick(20)
    return { ...opened, w }
  }

  test('stand over the conversation and lead to the web, to a conversation here, or to the clipboard', async () => {
    const { host } = await marked()
    expect(host.prop('bookmark-0', 'text')).toBe('A page with quite a lon…')
    await host.press('bookmark-0')
    await host.press('bookmark-2')
    await host.tick(20)
    expect(host.opened).toEqual(['https://docs.example.com/plan'])
    expect(host.clipboard).toEqual(['iii://storage/files/plan.pdf'])
    await host.press('bookmark-1')
    await host.tick(20)
    expect(host.prop('conversation', 'title')).toBe('#zebra')
    // Without any, they take no room.
    expect(host.findAll('bookmarks')).toHaveLength(0)
  })

  test('a change that was not taken says why, with the link that was typed, until it is put away', async () => {
    const { host, did, w, say } = await marked({}, [])
    expect(host.findAll('bookmarks-refused')).toHaveLength(0)
    const reason = 'This channel is archived.'
    w.conversations[2] = { ...w.conversations[2], archived: true, bookmarks_refused: { reason, links: [three[0]] } }
    await say({ type: 'lists' })
    await host.tick(20)
    expect(host.prop('bookmarks-why', 'text')).toBe(`${reason}\n${three[0].title}`)
    // Many of them leave the buttons in sight.
    const links = Array.from({ length: 20 }, (_, i) => ({
      url: `https://e.com/${i}`,
      title: `${i} ${'long '.repeat(20)}`,
    }))
    w.conversations[2] = { ...w.conversations[2], bookmarks_refused: { reason, links } }
    await say({ type: 'lists' })
    await host.tick(20)
    const lines = String(host.prop('bookmarks-why', 'text')).split('\n')
    expect([lines.length, lines[4]]).toEqual([5, 'And 17 more'])
    expect(Math.max(...lines.map((l) => l.length))).toBeLessThanOrEqual(48)
    w.conversations[2] = { ...w.conversations[2], bookmarks_refused: { reason, links: [three[0]] } }
    await say({ type: 'lists' })
    await host.tick(20)
    await host.press('copy-refused')
    await host.tick(20)
    expect(host.clipboard).toEqual([three[0].url])
    await host.press('put-away')
    await host.tick(20)
    expect(did('conversation::bookmarks')).toEqual([{ conversation: 'qa', bookmarks: [], before: [] }])
  })

  test('a new one takes the title of its page, unless one writes another', async () => {
    const { host, did } = await marked()
    await host.press('add-bookmark')
    await host.type('bookmark-link', 'javascript:alert(1)')
    expect(host.prop('bookmark-link', 'error')).toBe('This is not a link.')
    expect(host.prop('save-bookmark', 'enabled')).toBe(false)
    await host.type('bookmark-link', 'example.com/a')
    await host.tick(500)
    expect(host.prop('bookmark-title', 'value')).toBe('The page at https://example.com/a')
    await host.press('save-bookmark')
    await host.tick(20)
    const title = 'The page at https://example.com/a'
    expect(did('conversation::bookmarks')).toEqual([
      { conversation: 'qa', bookmarks: [...three, { title, url: 'https://example.com/a' }], before: three },
    ])
    expect(host.prop('bookmark-sheet', 'open')).toBe(false)
  })

  test('when somebody changed them meanwhile one is told once, and then it goes to theirs', async () => {
    const { host, did, w, say } = await marked({ actionMenu: pick('Edit…') })
    await host.longPress('bookmark-0')
    await host.tick(20)
    await host.type('bookmark-title', 'The plan')
    const theirs = [three[1], three[0]]
    w.conversations[2] = { ...w.conversations[2], bookmarks: theirs }
    await say({ type: 'lists' })
    Object.assign(w, { failing: { 'conversation::bookmarks': 'Somebody did.' }, code_of_failing: 'CHANGED_MEANWHILE' })
    await host.press('save-bookmark')
    await host.tick(20)
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Somebody did.' })
    expect(host.prop('bookmark-title', 'value')).toBe('The plan')
    w.failing = {}
    await host.press('save-bookmark')
    await host.tick(20)
    const [first, then] = did('conversation::bookmarks')
    expect(first.before).toEqual(three)
    expect(then).toEqual({
      conversation: 'qa',
      bookmarks: [three[1], { ...three[0], title: 'The plan' }],
      before: theirs,
    })
  })

  test('one is taken away from its menu, and twenty are the most', async () => {
    const many = Array.from({ length: 20 }, (_, i) => ({ title: `Page ${i}`, url: `https://example.com/${i}` }))
    const { host, did } = await marked({ actionMenu: pick('Remove') }, many)
    expect(host.prop('add-bookmark', 'visible')).toBe(false)
    await host.longPress('bookmark-3')
    await host.tick(20)
    expect(did('conversation::bookmarks')[0].bookmarks).toHaveLength(19)
  })
})

describe('channels to find', () => {
  const browsing = async () => {
    const w = arranged()
    w.channels = [
      channel('general', { joined: true, topic: 'For everyone', people: 3 }),
      channel('support', { people: 1 }),
      channel('old-plans', { joined: true, archived: true }),
    ]
    const opened = await open(w, { actionMenu: () => -1 })
    await opened.host.itemPress('conversations', 'browse')
    await opened.host.tick(20)
    return { ...opened, w }
  }

  test('first those one can join, the archived ones folded at the end', async () => {
    const { host } = await browsing()
    expect(host.items('channels')).toMatchObject([
      { title: 'support', subtitle: '1 person', joins: true },
      { title: 'general', subtitle: '3 people · For everyone', opens: true },
      { title: '1 archived' },
    ])
    await host.itemPress('channels', 'archived')
    expect(host.keys('channels')).toEqual(['support', 'general', 'archived', 'old-plans'])
  })

  test('one is joined there, and opened', async () => {
    const { host, did, w } = await browsing()
    w.channels[1].joined = true
    await host.itemEmit('channels', 'support', { type: 'Button', text: 'Join' }, 'press')
    await host.tick(20)
    expect(did('conversation::join')).toEqual([{ conversation: 'support' }])
    // It stays where it was.
    expect(host.items('channels')[0]).toMatchObject({ title: 'support', opens: true, joining: false })
    await host.itemPress('channels', 'general')
    await host.tick(20)
    expect(host.findAll('browse')).toHaveLength(0)
    expect(host.prop('conversation', 'title')).toBe('#general')
  })

  test('the worker looks for the words, and says when there is none or when it cannot', async () => {
    const { host, did, w } = await browsing()
    await host.type('find-channel', 'pay')
    await host.tick(300)
    expect(did('conversation::browse').at(-1)).toEqual({ query: 'pay' })
    expect(host.prop('no-channel', 'title')).toBe('No channel is called that')
    w.failing['conversation::browse'] = 'Not now.'
    await host.type('find-channel', 'payment')
    await host.tick(300)
    expect(host.prop('no-channel', 'description')).toBe('Not now.')
    w.failing = {}
    await host.type('find-channel', '')
    await host.tick(300)
    expect(host.keys('channels')).toContain('support')
  })

  test('one that is made there is opened, and the page goes', async () => {
    const { host } = await browsing()
    await host.press('create-channel')
    await host.tick(20)
    await host.type('name', 'payments')
    await host.press('create')
    await host.tick(20)
    expect(host.prop('conversation', 'title')).toBe('#payments')
    expect(host.findAll('browse')).toHaveLength(0)
  })
})
