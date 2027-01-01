/** How the page looks where it is more than the app's own pieces: faces, counts, a list beside a conversation, a thread beside it. */
import { inflateSync } from 'node:zlib'
import { describe, expect, test } from 'vitest'
import { HUES, hueOf } from '../../ui/src/hue'
import { message, open, person, world } from './fake'

const BIA = { name: 'bia', display_name: 'Bia Ramos' }
type Host = Awaited<ReturnType<typeof open>>['host']

/** The points of a picture as the page makes them: each one's colour, and how full it is. */
function points(uri: string) {
  const [head, body] = uri.split(',')
  expect(head).toBe('data:image/png;base64')
  const bytes = Buffer.from(body, 'base64')
  const parts = new Map<string, Buffer>()
  for (let at = 8; at < bytes.length; ) {
    const size = bytes.readUInt32BE(at)
    parts.set(bytes.toString('latin1', at + 4, at + 8), bytes.subarray(at + 8, at + 8 + size))
    at += size + 12
  }
  const [width, height] = [0, 4].map((at) => (parts.get('IHDR') as Buffer).readUInt32BE(at))
  const data = inflateSync(parts.get('IDAT') as Buffer)
  const row = width / 4 + 1
  expect(data).toHaveLength(row * height)
  return (x: number, y: number) => {
    const which = (data[y * row + 1 + (x >> 2)] >> (6 - 2 * (x & 3))) & 3
    const colour = (parts.get('PLTE') as Buffer).subarray(which * 3, which * 3 + 3)
    return [`#${colour.toString('hex').toUpperCase()}`, (parts.get('tRNS') as Buffer)[which]]
  }
}
/** Whether something black is written across the middle. */
const isWritten = (uri: string) => {
  const at = points(uri)
  return Array.from({ length: 96 * 24 }, (_, i) => at(i % 96, 36 + Math.floor(i / 96))).some(
    ([colour, full]) => colour === '#0A0A0A' && full === 255,
  )
}

/** A computer's window: the app's own rail is not in the width. */
const wide = async (host: Host, width = 1368) => {
  await host.env({ windowClass: 'wide', platform: 'web', width, height: 900 })
  await host.tick(20)
}
const into = async (host: Host, key = 'general') => {
  await host.itemPress('conversations', key, { testTag: 'conversation-row' })
  await host.tick(20)
}
const press = async (host: Host, id: string) => {
  await host.press(id)
  await host.tick(20)
}

describe('a face', () => {
  test('is full in the colour the person has everywhere, with the letters of their name on it', async () => {
    const w = world()
    const { host } = await open(w)
    const face = (host.items('conversations').at(-1) as { face: string }).face
    expect(points(face)(2, 2)).toEqual([HUES[hueOf('bia')], 255])
    expect(isWritten(face)).toBe(true)
  })

  test('of a name in other letters is the one that the app draws', async () => {
    const w = world()
    const nao = { name: 'nao', display_name: '直子' }
    w.messages = [message('a', 1, 'words'), message('b', 2, 'words', { person: nao })]
    const { host } = await open(w)
    await into(host)
    const rows = host.items('messages') as { key: string; face: string | null }[]
    const [a, b] = ['a', 'b'].map((key) => rows.find((r) => r.key === key) as { face: string | null })
    expect(a.face).not.toBeNull()
    expect(b.face).toBeNull()
  })

  test('gets its letters a few at a time, and all of them get theirs', async () => {
    const w = world()
    w.messages = Array.from({ length: 30 }, (_, i) =>
      message(`m${i}`, i + 1, 'words', { person: { name: `p${i}`, display_name: `P${i} Q` } }),
    )
    const { host } = await open(w)
    await into(host)
    await host.tick(200)
    const faces = (host.items('messages') as { kind: number; face: string }[]).filter((r) => r.kind === 0)
    expect(faces.length).toBeGreaterThan(20)
    expect(faces.every((r) => isWritten(r.face))).toBe(true)
  })
})

test('a count is its digits as a picture, and words for who hears it', async () => {
  const w = world()
  w.conversations[1].unread = 120
  const { host } = await open(w)
  const row = host.items('conversations')[2] as { digits: string; counted: string }
  expect(row.counted).toBe('120 unread')
  expect(isWritten(row.digits)).toBe(true)
  expect(points(row.digits)(1, 1)[1]).toBe(0)
})

test('a row says at what time of today something was said, and of what is older how long ago that is', async () => {
  const w = world()
  // What the test's device has for now.
  const now = 1_798_000_100_000
  const [today, before] = [now, now - 3 * 86_400_000]
  const { host, say } = await open(
    w,
    {},
    { 'when::days': () => ({ days: [{ from: today - 1000, to: today + 80_000_000, label: 'Today' }] }) },
  )
  w.conversations[0].last = { at: today, text: 'now', mine: false, person: BIA } as never
  w.conversations[1].last = { at: before, text: 'then', mine: false, person: BIA } as never
  await say({ type: 'lists' })
  await host.tick(50)
  const [, a, b] = host.items('conversations') as { atStyle: number }[]
  // An item carries an enum's place in the catalogue: these are `time` and `short`.
  expect([a.atStyle, b.atStyle]).toEqual([4, 1])
})

test('who pinned a message stands beside the name, or under it where there is no room for both', async () => {
  const w = world()
  const long = { name: 'bia', display_name: 'Beatriz Ramos de Oliveira' }
  w.messages = [
    message('a', 1, 'words', { pinned: BIA } as never),
    message('b', 2, 'words', { person: long, pinned: BIA } as never),
  ]
  const { host } = await open(w)
  await host.env({ width: 390 })
  await into(host)
  const where = () =>
    (host.items('messages') as Record<string, unknown>[])
      .filter((r) => String(r.tag).startsWith('Pinned by'))
      .map((r) => [r.key, r.hasTag, r.hasLongTag])
  expect(where()).toEqual([
    ['a', true, false],
    ['b', false, true],
  ])
  await wide(host)
  expect(where()).toEqual([
    ['a', true, false],
    ['b', true, false],
  ])
})

describe('on a wide window', () => {
  test('the list has names only, and what is new stands out', async () => {
    const w = world()
    w.conversations[0].unread = 1
    w.conversations[1].unread = 0
    const { host } = await open(w)
    await wide(host)
    const [, general, secret] = host.items('conversations') as Record<string, unknown>[]
    expect([general.kind, secret.kind]).toEqual([2, 2])
    expect(general.tone).not.toBe(secret.tone)
    // The picture of a person is too small for letters here.
    expect(isWritten((host.items('conversations').at(-1) as { face: string }).face)).toBe(false)
    await into(host, 'secret')
    expect(host.items('conversations')[2]).toMatchObject({ selected: true })
  })

  test('on a computer the list and the conversation have heads of their own, on a tablet the bar of the app', async () => {
    const { host } = await open(world())
    await wide(host)
    await into(host)
    expect(host.prop('chat-title', 'text')).toBe('Team chat')
    expect(host.prop('conversation-title', 'text')).toBe('#general')
    expect(host.prop('team-chat', 'topBar')).toBe(false)
    await host.env({ platform: 'ipados' })
    await host.tick(20)
    expect(host.findAll('chat-title')).toHaveLength(0)
    expect(host.prop('team-chat', 'topBar')).toBe(true)
  })

  test('the menu of a message opens at it, with the way to react', async () => {
    const offered: string[][] = []
    const actionMenu = (menu: { actions: { label: string }[] }) => {
      offered.push(menu.actions.map((a) => a.label))
      return 0
    }
    const { host } = await open(world(), { actionMenu })
    await wide(host)
    await into(host)
    await host.itemPress('messages', 'b', { testTag: 'menu' })
    await host.tick(20)
    expect(offered[0].slice(0, 2)).toEqual(['React…', 'Reply in a thread'])
    expect(host.prop('menu-sheet', 'open')).toBeFalsy()
    expect(host.prop('reactions', 'open')).toBe(true)
  })
})

describe('on a phone', () => {
  const width = (host: Host, of: string) => host.findAll(of, { templates: true })[0].props?.width ?? null

  test('a card takes the line, and on an open foldable no more than it is worth', async () => {
    const { host } = await open(world())
    await host.env({ windowClass: 'compact', platform: 'ios', width: 390, height: 844 })
    await into(host)
    expect([width(host, 'file-0'), width(host, 'page-0')]).toEqual([null, null])
    await host.env({ windowClass: 'wide', width: 879, height: 648 })
    await host.tick(20)
    expect([width(host, 'file-0'), width(host, 'page-0')]).toEqual([340, 400])
  })

  test('the field has what the keyboard has not', async () => {
    const { host } = await open(world())
    await host.env({ windowClass: 'compact', platform: 'ios', width: 390, height: 844 })
    await into(host)
    const there = (id: string) => host.findAll(id).length
    expect(['attach', 'format', 'add-emoji', 'mention', 'send'].map(there)).toEqual([1, 1, 1, 0, 1])
    await wide(host)
    expect(there('mention')).toBe(1)
  })
})

test('an edit is said in a word, and only what asks for a look has a sign', async () => {
  const w = world()
  w.messages = [
    message('a', 1, 'words', { edited: true }),
    message('b', 2, 'words', { edited: true, doubt: 'changed_key' } as never),
    message('c', 3, 'words'),
  ]
  const { host } = await open(w)
  await into(host)
  const said = (host.items('messages') as Record<string, unknown>[]).map((r) => [
    r.key,
    r.hasNote,
    r.hasNoteIcon,
    r.note,
  ])
  expect(said).toContainEqual(['a', true, false, '(edited)'])
  expect(said).toContainEqual(['b', true, true, expect.stringContaining('a key you have not accepted')])
  expect(said).toContainEqual(['c', false, false, ''])
})

describe('a thread beside its conversation', () => {
  const answered = () => {
    const w = world()
    w.messages = [
      message('a', 1, 'Which build?', { replies: { count: 1, unread: 0, last_at: 2, people: [person(BIA)] } as never }),
      message('r', 2, 'This one', { thread: 'a' }),
    ]
    return w
  }
  const opened = async () => {
    const app = await open(answered())
    await wide(app.host)
    await into(app.host)
    await app.host.itemPress('messages', 'a', { testTag: 'answers' })
    await app.host.tick(20)
    return app
  }

  test('stands there with its own field, and is closed', async () => {
    const { host, did } = await opened()
    expect(host.findAll('beside')).toHaveLength(1)
    expect(host.findAll('thread')).toHaveLength(0)
    await host.type('reply', 'Thanks')
    await press(host, 'send-reply')
    expect(did('message::send').at(-1)).toMatchObject({ thread: 'a', text: 'Thanks' })
    await press(host, 'close-thread')
    expect(host.findAll('beside')).toHaveLength(0)
    expect(host.find('message')).toBeTruthy()
  })

  test('the keys send from the field that was written in last', async () => {
    const { host, did } = await opened()
    await host.type('reply', 'In the thread')
    await host.shortcut('mod+enter')
    await host.tick(20)
    await host.type('message', 'In the channel')
    await host.shortcut('mod+enter')
    await host.tick(20)
    expect(did('message::send').map((m) => [m.text, m.thread ?? null])).toEqual([
      ['In the thread', 'a'],
      ['In the channel', null],
    ])
  })

  test('is a page of its own where there is no room, as soon as there is none', async () => {
    const { host } = await opened()
    await host.env({ width: 1028 })
    await host.tick(20)
    expect(host.findAll('beside')).toHaveLength(0)
    expect(host.prop('thread', 'title')).toBe('Replies')
  })

  test('goes with its conversation', async () => {
    const { host } = await opened()
    await into(host, 'secret')
    expect(host.findAll('beside')).toHaveLength(0)
    await into(host)
    expect(host.findAll('beside')).toHaveLength(0)
  })
})

describe('on a phone that opens', () => {
  const flat = { platform: 'ios', posture: 'flat', hinge: null } as const
  const closed = { ...flat, windowClass: 'compact', width: 466, height: 624 } as const
  const upright = { ...flat, windowClass: 'compact', width: 669, height: 813 } as const
  const onItsSide = { ...flat, windowClass: 'wide', width: 879, height: 648 } as const
  const book = { ...onItsSide, posture: 'book', hinge: { at: 393, size: 20 } } as const
  const standing = { ...upright, posture: 'tabletop', hinge: { at: 411, size: 20 } } as const
  type Pose = typeof closed | typeof upright | typeof onItsSide | typeof book | typeof standing
  const turn = async (host: Host, pose: Pose) => {
    await host.env(pose)
    await host.tick(20)
  }
  const there = (host: Host, id: string) => host.findAll(id).length
  const answered = () => {
    const w = world()
    w.messages = [
      message('a', 1, 'Which build?', { replies: { count: 1, unread: 0, last_at: 2, people: [person(BIA)] } as never }),
      message('r', 2, 'This one', { thread: 'a' }),
    ]
    return w
  }

  test('the list and the conversation stand beside each other, each with a head of its own', async () => {
    const { host } = await open(world())
    await turn(host, upright)
    await into(host)
    expect(['split', 'pages', 'chat-title', 'conversation-title'].map((id) => there(host, id))).toEqual([0, 1, 1, 1])
    expect([host.prop('first-page', 'width'), host.prop('team-chat', 'topBar')]).toEqual([252, false])
    await turn(host, onItsSide)
    expect(host.prop('first-page', 'width')).toBe(300)
    await into(host, 'secret')
    expect(there(host, 'pages')).toBe(1)
    expect(host.logs.filter((l) => l.level === 'error')).toEqual([])
  })

  test('closed it is a phone as any other, and so is one on its side that does not open', async () => {
    const { host } = await open(world())
    for (const pose of [closed, { ...closed, width: 678, height: 412 }, { ...closed, width: 844, height: 390 }]) {
      await turn(host, pose as Pose)
      expect([there(host, 'split'), there(host, 'pages')]).toEqual([1, 0])
    }
  })

  test('half open as a book each has its half, and nothing stands in the bend', async () => {
    const { host } = await open(answered())
    await turn(host, book)
    await into(host)
    expect([host.prop('first-page', 'width'), there(host, 'conversation-title')]).toEqual([393, 1])
    await host.itemPress('messages', 'a', { testTag: 'answers' })
    await host.tick(20)
    // The thread takes the place of the list, and has the other half.
    expect([there(host, 'first-page'), host.prop('beside', 'width')]).toEqual([0, 466])
    await press(host, 'close-thread')
    expect(there(host, 'first-page')).toBe(1)
  })

  test('standing half open it is read above the bend, and written under it', async () => {
    const { host } = await open(world())
    await turn(host, standing)
    expect([there(host, 'first-page'), there(host, 'conversation')]).toEqual([1, 0])
    await into(host)
    expect([there(host, 'first-page'), host.prop('above', 'height'), there(host, 'conversations')]).toEqual([0, 411, 1])
    // Another one is opened from under the field.
    await into(host, 'secret')
    expect(host.prop('above', 'height')).toBe(411)
    await turn(host, upright)
    expect([there(host, 'first-page'), host.prop('above', 'height') ?? null]).toEqual([1, null])
  })

  test('a list at its end is called there again as the phone bends', async () => {
    const { host, allKeys } = await open(world())
    await turn(host, onItsSide)
    await into(host)
    const ends = [allKeys('messages').at(-1)]
    for (const pose of [book, onItsSide, upright, standing]) {
      await turn(host, pose)
      ends.push(allKeys('messages').at(-1))
      // And once more when it has its new height.
      await host.tick(300)
      ends.push(allKeys('messages').at(-1))
    }
    expect(ends.every((end, i) => String(end).startsWith('end ') && end !== ends[i - 1])).toBe(true)
  })

  test('opened and closed, the conversation stays, and what was being written', async () => {
    const { host } = await open(world())
    await turn(host, closed)
    await into(host)
    await host.type('message', 'Half a thou')
    for (const pose of [upright, standing, upright, onItsSide, book, closed]) {
      await turn(host, pose)
      expect([pose.width, pose.posture, host.find('message').props?.value]).toEqual([
        pose.width,
        pose.posture,
        'Half a thou',
      ])
    }
    expect(host.logs.filter((l) => l.level === 'error')).toEqual([])
  })

  test('a thread is a page of its own where the two would be too narrow', async () => {
    const { host } = await open(answered())
    await turn(host, onItsSide)
    await into(host)
    await host.itemPress('messages', 'a', { testTag: 'answers' })
    await host.tick(20)
    expect([there(host, 'beside'), there(host, 'first-page')]).toEqual([1, 0])
    await turn(host, upright)
    expect([there(host, 'beside'), host.prop('thread', 'title')]).toEqual([0, 'Replies'])
  })
})

test('a window that is made wide is told so before its new width, and the messages stay', async () => {
  const w = world()
  const options = ['Thu 15:00', 'Fri 10:00', 'Monday'].map((text) => ({
    ...{ text, mine: false, my_number: null, people: [], total: 0 },
  }))
  const ask = { question: 'When?', several: false, count: false, options, waiting: [], asked: 0, answered: 0 }
  w.messages = [message('a', 1, '', { ask }), message('b', 2, 'Here')]
  const { host } = await open(w)
  await into(host)
  await wide(host, 1440)
  for (const width of [720, 378, 330, 1440]) {
    await host.env({ width })
    await host.tick(20)
    expect([width, host.keys('messages')]).toEqual([width, ['a', 'new', 'b']])
    expect(host.findAll({ type: 'IconButton' }).every((b) => Number(b.props?.size ?? 24) > 20)).toBe(true)
  }
  expect(host.logs.filter((l) => l.level === 'error')).toEqual([])
})

test('the search over a conversation looks through that one', async () => {
  const { host, did } = await open(
    world(),
    {},
    { 'message::search': () => ({ hits: [], next: null, total: 0, filters: [], incomplete: false }) },
  )
  await into(host)
  await press(host, 'search-here')
  await host.tick(400)
  expect(did('message::search').at(-1)).toMatchObject({ query: expect.stringContaining('in:#general') })
})
