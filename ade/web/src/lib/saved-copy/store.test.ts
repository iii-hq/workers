import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Conversation } from '@/types/chat'
import { metaFromSavedRow, savedListRows } from './list'
import { memoryIndexedDb } from './memory-idb'
import { forgetSavedCopy, openSavedCopy, SAVED_COPY_LIMITS } from './store'

const NOW = 1_800_000_000_000
const row = (session_id: string) => ({ session_id })
const ids = (saved: { value: { session_id: string }[] } | null) =>
  saved?.value.map((each) => each.session_id)

beforeEach(() => {
  vi.spyOn(Date, 'now').mockReturnValue(NOW)
})
afterEach(() => {
  vi.restoreAllMocks()
})

describe('the saved copy', () => {
  it('gives back what was saved, and when', async () => {
    const { factory } = memoryIndexedDb()
    const copy = openSavedCopy('garden', factory)
    await copy.writeList([row('a'), row('b')], NOW - 5)

    const next = openSavedCopy('garden', factory)
    expect(await next.readList()).toEqual({
      value: [row('a'), row('b')],
      savedAt: NOW - 5,
    })
  })

  it('shows nothing of another engine, and drops it at the first write', async () => {
    const memory = memoryIndexedDb()
    const old = openSavedCopy('garden', memory.factory)
    await old.writeList([row('a')], NOW)

    const other = openSavedCopy('kitchen', memory.factory)
    expect(await other.readList()).toBeNull()

    await other.writeList([row('z')], NOW)
    expect(JSON.stringify(memory.dump())).not.toContain('"a"')
    expect(await openSavedCopy('garden', memory.factory).readList()).toBeNull()
  })

  it('takes a deleted chat out at once, and no other tab writes it back', async () => {
    const { factory } = memoryIndexedDb()
    const here = openSavedCopy('garden', factory)
    const otherTab = openSavedCopy('garden', factory)
    await here.writeList([row('a'), row('b')], NOW - 9)

    await here.deleteChats(['a'], NOW - 5)
    expect(ids(await otherTab.readList())).toEqual(['b'])

    await otherTab.writeList([row('a'), row('b')], NOW)
    expect(ids(await here.readList())).toEqual(['b'])
  })

  it('remembers a deleted chat before anything is saved', async () => {
    const { factory } = memoryIndexedDb()
    await openSavedCopy('garden', factory).deleteChats(['a'], NOW - 5)
    // Another tab, with a list from before.
    const tab = openSavedCopy('garden', factory)
    await tab.writeList([row('a'), row('b')], NOW - 4)
    expect(ids(await tab.readList())).toEqual(['b'])
  })

  it('takes nothing out of another engine’s copy', async () => {
    const { factory } = memoryIndexedDb()
    const garden = openSavedCopy('garden', factory)
    await garden.writeList([row('a')], NOW - 9)
    await openSavedCopy('kitchen', factory).deleteChats(['a'], NOW - 5)
    expect(ids(await garden.readList())).toEqual(['a'])
    // A page that does not know whose it is takes it out all the same.
    await openSavedCopy('', factory).deleteChats(['a'], NOW - 5)
    expect(ids(await garden.readList())).toEqual([])
  })

  it('keeps the newer of two copies', async () => {
    const { factory } = memoryIndexedDb()
    const copy = openSavedCopy('garden', factory)
    await copy.writeList([row('new')], NOW)
    await copy.writeList([row('old')], NOW - 1)
    expect(ids(await copy.readList())).toEqual(['new'])
  })

  it('starts over when the clock was wrong', async () => {
    const { factory } = memoryIndexedDb()
    const copy = openSavedCopy('garden', factory)
    const ahead = NOW + SAVED_COPY_LIMITS.ageMs / 2
    vi.mocked(Date.now).mockReturnValue(ahead)
    await copy.writeList([row('from a month ahead')], ahead)
    expect(ids(await copy.readList())).toEqual(['from a month ahead'])

    vi.mocked(Date.now).mockReturnValue(NOW)
    expect(await copy.readList()).toBeNull()
    await copy.writeList([row('now')], NOW)
    expect(ids(await copy.readList())).toEqual(['now'])
  })

  it('keeps no list that is too long, nor the one from before', async () => {
    const { factory } = memoryIndexedDb()
    const copy = openSavedCopy('garden', factory)
    await copy.writeList([row('a')], NOW - 1)
    await copy.writeList([row('x'.repeat(SAVED_COPY_LIMITS.length))], NOW)
    expect(await copy.readList()).toBeNull()
  })

  it('counts the UTF-8 bytes of list titles', async () => {
    const copy = openSavedCopy('garden', memoryIndexedDb().factory)
    const rows = (letter: string) =>
      Array.from({ length: 200 }, (_, n) => ({
        session_id: String(n),
        title: letter.repeat(900),
      }))
    await copy.writeList(rows('a'), NOW - 1)
    expect((await copy.readList())?.value).toHaveLength(200)
    await copy.writeChat('0', ['old'], NOW - 1)
    await copy.writeList(rows('水'), NOW)
    expect(await copy.readChat('0')).toBeNull()
    expect(await copy.readList()).toBeNull()
  })

  it('remembers the chats that were deleted last, up to the limit', async () => {
    const memory = memoryIndexedDb()
    const copy = openSavedCopy('garden', memory.factory)
    await copy.writeList([row('a')], NOW - 1)
    const many = SAVED_COPY_LIMITS.deleted + 1
    for (let n = 0; n < many; n += 1)
      await copy.deleteChats([`d${n}`], NOW - many + n)
    await copy.writeList([row('d0'), row('d1'), row('b')], NOW)
    expect(ids(await copy.readList())).toEqual(['d0', 'b'])
    expect(Object.keys(memory.dump().index ?? {})).toHaveLength(many)
  })

  it('shows nothing that is older than the limit', async () => {
    const { factory } = memoryIndexedDb()
    const copy = openSavedCopy('garden', factory)
    await copy.writeList([row('a')], NOW)
    vi.mocked(Date.now).mockReturnValue(NOW + SAVED_COPY_LIMITS.ageMs + 1)
    expect(await copy.readList()).toBeNull()
  })

  it('leaves nothing when it is forgotten', async () => {
    const memory = memoryIndexedDb()
    await openSavedCopy('garden', memory.factory).writeList([row('a')], NOW)
    await forgetSavedCopy(memory.factory)
    expect(memory.dump()).toEqual({})
  })

  it('is just not there where the browser stores nothing', async () => {
    const refuses = {
      open: () => {
        throw new Error('SecurityError')
      },
    } as unknown as IDBFactory
    for (const factory of [undefined, refuses]) {
      const copy = openSavedCopy('garden', factory)
      await copy.writeList([row('a')], NOW)
      await copy.deleteChats(['a'], NOW)
      expect(await copy.readList()).toBeNull()
    }
    await forgetSavedCopy(undefined)
  })

  it('keeps what it had when the disk is full', async () => {
    const memory = memoryIndexedDb()
    const copy = openSavedCopy('garden', memory.factory)
    expect(await copy.writeList([row('a')], NOW - 1)).toBe(true)
    memory.fill()
    expect(await copy.writeList([row('b')], NOW)).toBe(false)
    expect(ids(await copy.readList())).toEqual(['a'])
  })
})

describe('the last chats', () => {
  const said = (text: string) => ({ text })
  const texts = (saved: { value: { text: string }[] } | null) =>
    saved?.value.map((each) => each.text)

  /** A copy whose list holds these chats. */
  const listing = async (factory: IDBFactory, ...listed: string[]) => {
    const copy = openSavedCopy('garden', factory)
    await copy.writeList(listed.map(row), NOW - 100)
    return copy
  }

  it('gives back the end of a chat, for its own engine alone', async () => {
    const { factory } = memoryIndexedDb()
    const copy = await listing(factory, 'a')
    await copy.writeChat('a', [said('hi'), said('hello')], NOW - 5)
    expect(await copy.readChat('a')).toEqual({
      value: [said('hi'), said('hello')],
      savedAt: NOW - 5,
    })
    expect(await copy.readChat('b')).toBeNull()
    expect(await openSavedCopy('kitchen', factory).readChat('a')).toBeNull()
  })

  it.each(['panel', 'refresh'])(
    'keeps the newest server revision when the %s writes first',
    async (first) => {
      const { factory } = memoryIndexedDb()
      const panel = await listing(factory, 'a')
      const other = openSavedCopy('garden', factory)
      await panel.writeChat('a', [said('start')], NOW - 10, { revision: 1 })
      const save = () =>
        panel.writeChat('a', [said('question')], NOW, { revision: 2 })
      const refresh = () =>
        other.writeChat('a', [said('reply')], NOW - 5, {
          revision: 3,
          refresh: true,
        })
      if (first === 'panel') {
        await save()
        await refresh()
      } else {
        await refresh()
        await save()
      }
      expect(texts(await panel.readChat('a'))).toEqual(['reply'])
      expect((await panel.chatRevisions()).get('a')).toBe(3)
    },
  )

  it('uses local time when revisions match', async () => {
    const copy = await listing(memoryIndexedDb().factory, 'a')
    await copy.writeChat('a', [said('first')], NOW - 5, { revision: 2 })
    await copy.writeChat('a', [said('last')], NOW, {
      revision: 2,
      refresh: true,
    })
    await copy.writeChat('a', [said('middle')], NOW - 1, { revision: 2 })
    expect(texts(await copy.readChat('a'))).toEqual(['last'])
  })

  it('keeps the ones that were saved last, and none that is too old', async () => {
    const memory = memoryIndexedDb()
    const count = SAVED_COPY_LIMITS.chats + 2
    const all = Array.from({ length: count }, (_, n) => `c${n}`)
    const copy = await listing(memory.factory, ...all, 'new')
    for (let n = 0; n < count; n++)
      await copy.writeChat(`c${n}`, [said(`text ${n}`)], NOW - count + n)
    expect(await copy.readChat('c0')).toBeNull()
    expect(await copy.readChat('c1')).toBeNull()
    expect(texts(await copy.readChat('c2'))).toEqual(['text 2'])
    expect(JSON.stringify(memory.dump())).not.toContain('"text 1"')

    // The list stays longer than what was said.
    vi.mocked(Date.now).mockReturnValue(NOW + SAVED_COPY_LIMITS.chatAgeMs + 1)
    expect(await copy.readChat('c2')).toBeNull()
    expect(await copy.readList()).not.toBeNull()
    await copy.writeChat('new', [said('now')], Date.now())
    expect(JSON.stringify(memory.dump())).not.toContain('text 2')
  })

  it('leaves out the oldest messages of a long chat', async () => {
    const copy = await listing(memoryIndexedDb().factory, 'a')
    const half = 'x'.repeat(SAVED_COPY_LIMITS.length / 2)
    await copy.writeChat('a', [said(half), said(half), said('end')], NOW)
    expect((await copy.readChat('a'))?.value).toHaveLength(2)

    // Not even the last one fits: no older copy in its place.
    await copy.writeChat('a', [said(half + half)], NOW + 0)
    expect(await copy.readChat('a')).toBeNull()
  })

  it('keeps the newest messages that fit in UTF-8, including an exact fit', async () => {
    const copy = await listing(memoryIndexedDb().factory, 'a')
    const large = '水'.repeat(50_000)
    await copy.writeChat('a', [said(large), said(large), said('end')], NOW)
    expect(texts(await copy.readChat('a'))).toEqual([large, 'end'])

    const room = SAVED_COPY_LIMITS.length - JSON.stringify([said('')]).length
    const exact = 'x'.repeat(room)
    await copy.writeChat('a', [said(exact)], NOW)
    expect(texts(await copy.readChat('a'))).toEqual([exact])
    await copy.writeChat('a', [said('水'.repeat(100_000))], NOW)
    expect(await copy.readChat('a')).toBeNull()
  })

  it('loses the text of a deleted chat at once, and no tab writes it back', async () => {
    const memory = memoryIndexedDb()
    const here = await listing(memory.factory, 'a', 'b')
    const otherTab = openSavedCopy('garden', memory.factory)
    await here.writeChat('a', [said('secret')], NOW - 9)
    await here.deleteChats(['a'], NOW - 5)
    await otherTab.writeChat('a', [said('secret')], NOW)
    expect(JSON.stringify(memory.dump())).not.toContain('secret')
  })

  it('rejects a late transcript write in another tab after an archive', async () => {
    const memory = memoryIndexedDb()
    const copy = await listing(memory.factory, 'a', 'b')
    await copy.writeChat('a', [said('stays')], NOW - 9)
    await copy.writeChat('b', [said('archived elsewhere')], NOW - 8)
    const otherTab = openSavedCopy('garden', memory.factory)
    expect(ids(await otherTab.readList())).toEqual(['a', 'b'])
    await copy.writeList([row('a'), row('c')], NOW)
    expect(texts(await copy.readChat('a'))).toEqual(['stays'])
    // A tab that hasn't heard of it yet.
    expect(
      await otherTab.writeChat('b', [said('archived elsewhere')], NOW, {
        revision: 2,
      }),
    ).toBe(false)
    expect(JSON.stringify(memory.dump())).not.toContain('archived elsewhere')
  })

  it('keeps the newer of two copies', async () => {
    const copy = await listing(memoryIndexedDb().factory, 'a')
    await copy.writeChat('a', [said('new')], NOW)
    await copy.writeChat('a', [said('old')], NOW - 1)
    expect(texts(await copy.readChat('a'))).toEqual(['new'])
  })
})

describe('the saved list', () => {
  const chat = {
    id: 'a',
    title: 'Water the beans',
    description: 'What the chat is about',
    status: 'working',
    statusReason: 'running',
    kind: 'user',
    harness: 'iii',
    projectId: 'garden',
    workingDir: '/work/garden',
    sessionMetadata: {
      parent_session_id: 'p',
      title_manual: true,
      system_prompt: 'PRIVATE prompt',
      anything_new: 'PRIVATE value',
    },
    draftText: 'PRIVATE draft',
    messages: [{ id: 'm', role: 'user', content: 'PRIVATE message' }],
    createdAt: 1,
    updatedAt: 2,
  } as unknown as Conversation

  it('saves the fields a row is placed by, and nothing private', () => {
    const [saved] = savedListRows([chat])
    expect(saved).toEqual({
      session_id: 'a',
      title: 'Water the beans',
      kind: 'user',
      harness: 'iii',
      created_at: 1,
      updated_at: 2,
      metadata: {
        fs_scope: { root: '/work/garden' },
        parent_session_id: 'p',
        project_id: 'garden',
        title_manual: true,
      },
    })
    expect(JSON.stringify(saved)).not.toContain('PRIVATE')
  })

  it('keeps no key that a title begins with', () => {
    const title = 'Use sk-proj-abcdef0123456789 for the beans'
    const [saved] = savedListRows([{ ...chat, title }])
    expect(saved?.title).toBe('Use [masked] for the beans')
  })

  it('leaves out the new chat that nobody has sent', () => {
    expect(savedListRows([{ ...chat, draft: true }])).toEqual([])
  })

  it('never says that a chat is working', () => {
    const [saved] = savedListRows([chat])
    if (!saved) throw new Error('no row')
    const back = metaFromSavedRow(saved)
    expect(back.status).toBe('idle')
    expect(back.status_reason).toBeUndefined()
  })
})
