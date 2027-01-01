// @vitest-environment jsdom
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest'
import type { ConversationsApi } from '@/hooks/use-conversations'
import type { SessionMeta } from '@/lib/sessions/types'
import type { Attachment } from '@/types/chat'
import {
  channels,
  FakeChannel,
  FakeWindow,
  stall,
  storage,
} from './chat-windows.testkit'

/**
 * What a chat has unsent, while it moves between windows and while others
 * write it too: the real stores and the real windows of up to three pages,
 * each with modules of its own as in a browser, over one made-up server.
 */

const A = 'chat-a'
const SIDE = 'side-of-a'
const address = (id: string) => `http://ade.test/#/chat/${id}`

const server = vi.hoisted(() => ({
  sessions: new Map<string, Record<string, unknown>>(),
  stored: (id: string) => ({
    attachment_id: id,
    name: `${id}.txt`,
    size: 5,
    mime: 'text/plain',
  }),
  /** What a call waits for, or fails with, before it does anything. */
  read: async () => {},
  /** What its answer waits for on the way back. */
  answer: async () => {},
  save: async (_text: string | null) => {},
  /** What the answer of a save waits for, once the session has it. */
  saved: async () => {},
  store: async () => {},
  /** The files the sessions have, and what tells a page of its connection. */
  files: new Set<string>(),
  copies: 0,
  connections: new Set<(state: string) => void>(),
  /** No call reaches it, or comes back. */
  offline: false,
  reads: 0,
  tries: 0,
  /** The pages that are closed, by their modules. */
  closed: new Set<number>(),
  saves: [] as [string, string | null, string[] | undefined][],
}))
vi.mock('@/lib/attachments/store', async (original) => ({
  ...(await original<typeof import('@/lib/attachments/store')>()),
  uploadAttachments: async (_id: string, files: Attachment[]) => {
    try {
      await server.store()
    } catch {
      return { blocks: [], uploaded: [], failures: [] }
    }
    const uploaded = files.map(({ id, name }) => {
      let attachmentId = `s-${id}`
      if (server.files.has(attachmentId) || server.copies > 0) {
        attachmentId += `-${server.copies}`
      }
      server.files.add(attachmentId)
      return { id, name, attachmentId }
    })
    return { blocks: [], uploaded, failures: [] }
  },
}))
/** The session-manager: what it does with a call, and what it answers. */
async function answer(kind: number, id: string, input: Record<string, never>) {
  const { session_id: chat, attachment_id: file } = input
  switch (id) {
    case 'session::list':
      return { sessions: [...server.sessions.values()].map((s) => ({ ...s })) }
    case 'session::get': {
      server.reads += 1
      await server.read()
      const meta = { ...server.sessions.get(chat) }
      await server.answer()
      return { meta }
    }
    case 'session::get-attachment':
      return server.files.has(file) ? { attachment: {} } : null
    case 'session::delete-attachment': {
      server.files.delete(file)
      server.copies += 1
      const held = server.sessions.get(chat) as unknown as SessionMeta
      server.sessions.set(chat, {
        ...held,
        draft_attachments: held.draft_attachments?.filter(
          (one) => one.attachment_id !== file,
        ),
      })
      return {}
    }
    case 'session::set-draft': {
      const { draft, attachment_ids: ids } = input as {
        draft?: string
        attachment_ids?: string[]
      }
      // A page that is closed sends nothing any more.
      if (server.closed.has(kind)) return new Promise(() => {})
      server.tries += 1
      await server.save(draft ?? null)
      const lost = ids?.find((one) => !server.files.has(one))
      if (lost)
        throw new Error(
          `session/invalid_request: unknown attachment ${lost}; upload it with session::put-attachment first`,
        )
      server.saves.push([chat, draft ?? null, ids])
      land(chat, draft ?? '', ids)
      await server.saved()
      return {}
    }
    default:
      return {}
  }
}
/** The client of one page. Like the real one, it never answers a call the connection was lost under. */
const client = (kind: number) => ({
  addConnectionStateListener: (listener: (state: string) => void) => {
    server.connections.add(listener)
    listener('connected')
    return () => server.connections.delete(listener)
  },
  call: (
    id: string,
    input: Record<string, never>,
    { timeoutMs = 300_000 }: { timeoutMs?: number } = {},
  ) =>
    new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`Invocation of ${id} timed out`)),
        timeoutMs,
      )
      if (server.offline) return
      answer(kind, id, input)
        .then(resolve, reject)
        .finally(() => clearTimeout(timer))
    }),
})
vi.mock('@/lib/sessions/events', () => ({
  subscribeSessionDirectory: () => () => {},
  subscribeSessionTranscript: () => () => {},
}))

/** Written by nobody the windows hear of. */
function land(id: string, draft: string, ids?: string[]) {
  for (const one of ids ?? []) server.files.add(one)
  server.sessions.set(id, {
    ...server.sessions.get(id),
    draft: draft || undefined,
    ...(ids ? { draft_attachments: ids.map(server.stored) } : {}),
  })
}
const session = (id: string) => {
  const meta = server.sessions.get(id) as unknown as SessionMeta
  return {
    words: meta.draft ?? '',
    files: (meta.draft_attachments ?? []).map((a) => a.attachment_id).sort(),
  }
}

/** The modules of one page: nothing of theirs is another page's. */
async function modules(kind: number) {
  vi.resetModules()
  vi.doMock('@/lib/iii-client', () => ({
    getIiiClient: async () => client(kind),
  }))
  vi.doMock('@/lib/sessions/api', async (original) => ({
    ...(await original<typeof import('@/lib/sessions/api')>()),
    fetchTranscriptTail: async () => ({ items: [], hasMore: false }),
  }))
  return {
    react: await import('react'),
    dom: await import('react-dom/client'),
    store: await import('@/hooks/use-conversations'),
    windows: await import('./chat-windows'),
    leaving: await import('./chat-window-leaving'),
    sends: await import('./chat-sends'),
    refill: await import('./composer-refill'),
  }
}
let kinds: Awaited<ReturnType<typeof modules>>[]
let opened = 0
const closing: (() => Promise<void>)[] = []

const settle = (ms = 20) => vi.advanceTimersByTimeAsync(ms)
/** Past the half second a save waits for the next key. */
const saved = () => settle(700)

type Page = Awaited<ReturnType<typeof page>>
async function page(
  own: string | null = null,
  tab = new FakeWindow('', own ? address(own) : 'http://ade.test/#/'),
) {
  const kind = opened % kinds.length
  const m = kinds[kind]
  opened += 1
  server.closed.delete(kind)
  const view = {} as { api: ConversationsApi }
  function Probe({ sessions }: { sessions: boolean }) {
    view.api = m.store.useConversations(undefined, false, sessions)
    return null
  }
  const root = m.dom.createRoot(document.createElement('div'))
  const show = async (sessions = true) => {
    await m.react.act(async () => {
      root.render(m.react.createElement(Probe, { sessions }))
      await settle()
    })
  }
  const others = new Set(server.connections)
  await show()
  const mine = [...server.connections].filter((one) => !others.has(one))
  const forget = m.leaving.saveDraftsWith((chat) => view.api.saveDrafts(chat))
  let channel: FakeChannel | undefined
  const windows = new m.windows.ChatWindows({
    own,
    window: tab as unknown as Window,
    openChannel: () => {
      channel = new FakeChannel()
      return channel as unknown as BroadcastChannel
    },
    become: () => {},
  })
  const stop = windows.start({
    connectDrafts: (tell, read) => view.api.connectDrafts(tell, read),
    heardDraft: (news) => view.api.heardDraft(news),
    readDraft: (id) => view.api.readDraft(id),
    leaveDrafts: view.api.leaveDrafts,
    nothingUnderWay: m.leaving.nothingUnderWay,
    hasUnsavedWork: () => false,
    show: () => {},
  })
  // A closed page hears and says nothing any more.
  const over = () => {
    server.closed.add(kind)
    stop()
  }
  tab.addEventListener('pagehide', over)
  const gone = async () => {
    over()
    forget()
    await m.react.act(async () => root.unmount())
  }
  closing.push(gone)

  /** The composer of a chat, on the page as long as the chat is here. */
  const composer = (id: string) => {
    let on = false
    let words = ''
    const fill = () => {
      words = view.api.getDraftText(id) ?? ''
    }
    const look = () => {
      const here = windows.place(id) === 'here'
      if (here && !on) fill()
      on = here
    }
    look()
    windows.subscribe(look)
    m.refill.onComposerRefill(
      id,
      () => {
        if (on) fill()
      },
      () => words,
    )
    return {
      get words() {
        return on ? words : null
      },
      get files() {
        return (view.api.getDraftAttachments(id) ?? [])
          .map((a) => a.attachmentId ?? a.name)
          .sort()
      },
      type(text: string) {
        if (!on) throw new Error(`no composer: ${windows.place(id)}`)
        words = text
        view.api.setDraftText(id, text)
      },
      attach(...names: string[]) {
        view.api.setDraftAttachments(id, [
          ...(view.api.getDraftAttachments(id) ?? []),
          ...names.map((name) => ({
            id: name,
            name,
            size: 1,
            type: 'text/plain',
            file: new File(['x'], name),
          })),
        ])
      },
      /** Enter: the message goes, and the composer is empty. */
      send() {
        words = ''
        view.api.setDraftText(id, '')
        view.api.setDraftAttachments(id, [], { reason: 'submit' })
      },
    }
  }
  return {
    windows,
    tab,
    composer,
    api: () => view.api,
    /** The session-manager is away for the moment, or back. */
    sessions: show,
    /** The connection says how it is. */
    connection: (state: string) =>
      m.react.act(async () => {
        for (const tell of mine) tell(state)
        await settle()
      }),
    /** A message leaves a composer; the answer says that it arrived. */
    sending: (id: string) => {
      const settled = m.sends.beginChatSend(id)
      closing.push(async () => settled())
      return settled
    },
    /** It failed: its words go back into the draft, whoever shows it. */
    returned(id: string, text: string) {
      const typed = view.api.getDraftText(id)
      view.api.setDraftText(id, typed ? `${text}\n\n${typed}` : text)
      m.refill.refillComposers(id)
    },
    channel: () => channel as FakeChannel,
    /** Without a word, as in a crash. */
    crash: gone,
  }
}
/** The chat's own window, opened from `main`. */
async function open(main: Page, id = A) {
  const popup = new FakeWindow(`iii-chat-${id}`)
  popup.opener = main.tab
  main.tab.open.mockReturnValue(popup)
  main.windows.open(id)
  await settle()
  expect(popup.location.href).toBe(address(id))
  return page(id, popup)
}
const fails = async () => {
  throw new Error('timed out')
}
/** Fails the next `times`, and works from then on. */
const failing = (times = 1) => {
  let left = times
  return async () => {
    left -= 1
    if (left >= 0) throw new Error('timed out')
  }
}
/** A call that waits until the test lets it go on. */
function hanging() {
  let go = () => {}
  const wait = new Promise<void>((resolve) => {
    go = resolve
  })
  return { wait: () => wait, go: () => go() }
}

beforeAll(async () => {
  kinds = []
  for (const kind of [0, 1, 2]) kinds.push(await modules(kind))
}, 60_000)
beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.useFakeTimers()
  vi.spyOn(console, 'warn').mockImplementation(() => {})
  vi.spyOn(console, 'error').mockImplementation(() => {})
  channels.clear()
  storage.clear()
  localStorage.clear()
  server.sessions.clear()
  server.saves.length = 0
  server.read = async () => {}
  server.answer = async () => {}
  server.save = async () => {}
  server.saved = async () => {}
  server.store = async () => {}
  server.files.clear()
  server.copies = 0
  server.connections.clear()
  server.offline = false
  server.reads = 0
  server.tries = 0
  for (const id of [A, SIDE])
    server.sessions.set(id, {
      session_id: id,
      title: id,
      description: '',
      status: 'idle',
      metadata: {},
      created_at: 1,
      updated_at: 1,
      message_count: 1,
    })
})
afterEach(async () => {
  for (const close of closing.splice(0)) await close()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

describe('a chat that moves', () => {
  it('has its words and files in its own window, and back', async () => {
    const main = await page()
    const here = main.composer(A)
    here.type('half a thought')
    here.attach('one')
    const own = await open(main)
    const there = own.composer(A)
    expect(there.words).toBe('half a thought')
    expect(there.files).toEqual(['s-one'])
    there.type('a whole thought')
    main.windows.bringBack(A)
    await settle()
    expect(own.tab.closed).toBe(true)
    expect(here.words).toBe('a whole thought')
    expect(here.files).toEqual(['s-one'])
  })

  it('brings the last words of a window that is just closed, and saves them', async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    own.composer(A).type('last words')
    // Only this page has them now, and nobody presses a key here.
    server.save = fails
    own.tab.close()
    await settle()
    expect(here.words).toBe('last words')
    expect(session(A).words).toBe('')
    server.save = async () => {}
    await settle(10_000)
    expect(session(A).words).toBe('last words')
  })

  it('writes nothing that nobody typed', async () => {
    land(A, 'hello', ['f1'])
    const main = await page()
    const own = await open(main)
    main.windows.bringBack(A)
    await settle()
    await saved()
    expect(own.tab.closed).toBe(true)
    expect(main.composer(A).words).toBe('hello')
    expect(server.saves).toEqual([])
  })

  it('is back with a file where another device moved it in the same words', async () => {
    land(A, 'make @attachment(id="f1") it  red', ['f1'])
    const main = await page()
    const here = main.composer(A)
    await open(main)
    land(A, 'make  it @attachment(id="f1") red', ['f1'])
    main.windows.bringBack(A)
    await settle()
    await saved()
    expect(here.words).toBe('make  it  red')
    expect(here.files).toEqual(['f1'])
    const places = () =>
      main
        .api()
        .getDraftAttachments(A)
        ?.map((a) => a.offset)
    expect(places()).toEqual(['make  it '.length])
    // Moved back and forth: each return shows where it is now.
    for (const [draft, at] of [
      ['make @attachment(id="f1") it  red', 'make '.length],
      ['make  it @attachment(id="f1") red', 'make  it '.length],
    ] as const) {
      await open(main)
      land(A, draft, ['f1'])
      main.windows.bringBack(A)
      await settle()
      expect(places()).toEqual([at])
    }
    expect(server.saves).toEqual([])
  })

  it('shows what was unsent in a main window when it is opened by its address', async () => {
    const main = await page()
    main.composer(A).type('typed in the main window')
    const own = await page(A)
    await settle()
    expect(main.windows.place(A)).toBe('away')
    expect(own.composer(A).words).toBe('typed in the main window')
  })

  it('has its draft after a reload in the middle of a slow save', async () => {
    const main = await page()
    const own = await open(main)
    own.composer(A).type('last words')
    const slow = hanging()
    server.save = slow.wait
    await saved()
    own.tab.close()
    const again = await page(A, new FakeWindow('iii-chat-chat-a', address(A)))
    await settle()
    const there = again.composer(A)
    slow.go()
    await saved()
    expect(there.words).toBe('last words')
    expect(session(A).words).toBe('last words')
    expect(main.windows.place(A)).toBe('away')
  })
})

describe('a side chat open in the main window and in the own one', () => {
  const both = async () => {
    const main = await page()
    const here = main.composer(SIDE)
    here.type('question?')
    await saved()
    const own = await open(main)
    const there = own.composer(SIDE)
    expect(there.words).toBe('question?')
    return { main, here, own, there }
  }

  it.each([
    ['later', 5_000],
    ['before its empty draft was saved', 0],
  ])('is not asked twice when that window closes %s', async (_when, wait) => {
    const { here, own, there } = await both()
    there.send()
    await settle(wait)
    own.tab.close()
    await settle()
    expect(here.words).toBe('')
    await saved()
    expect(session(SIDE).words).toBe('')
  })

  it('has a follow-up typed there under the next key pressed here', async () => {
    const { here, there } = await both()
    there.type('question? And why?')
    await saved()
    expect(here.words).toBe('question? And why?')
    here.type(`${here.words} Please.`)
    await saved()
    expect(there.words).toBe('question? And why? Please.')
    expect(session(SIDE).words).toBe('question? And why? Please.')
  })

  it('and the other way round, with a file added and one taken out', async () => {
    const { main, here, there } = await both()
    here.attach('one', 'two')
    await saved()
    expect(there.files).toEqual(['s-one', 's-two'])
    main
      .api()
      .setDraftAttachments(
        SIDE,
        (main.api().getDraftAttachments(SIDE) ?? []).slice(1),
        { reason: 'remove' },
      )
    await saved()
    expect(there.files).toEqual(['s-two'])
    there.type('question? See two.')
    await saved()
    expect(session(SIDE)).toEqual({
      words: 'question? See two.',
      files: ['s-two'],
    })
  })

  it('leaves out a file taken out there while something is typed here', async () => {
    const { here, own, there } = await both()
    here.attach('one', 'two')
    await saved()
    own
      .api()
      .setDraftAttachments(
        SIDE,
        (own.api().getDraftAttachments(SIDE) ?? []).slice(1),
        { reason: 'remove' },
      )
    await settle(300)
    here.type('question? And more.')
    await saved()
    await saved()
    expect(here.files).toEqual(['s-two'])
    expect(there.words).toBe('question? And more.')
    expect(session(SIDE)).toEqual({
      words: 'question? And more.',
      files: ['s-two'],
    })
  })

  it('keeps what both typed at once, the same on both sides, and is done', async () => {
    const { here, there } = await both()
    here.type('question? One.')
    there.type('question? Two.')
    await settle(10_000)
    expect(here.words).toBe(there.words)
    expect(session(SIDE).words).toBe(here.words)
    for (const part of ['question?', 'One.', 'Two.'])
      expect(here.words?.split(part)).toHaveLength(2)
    expect(server.saves.length).toBeLessThan(8)
  })

  it('takes no start off that ends within a word', async () => {
    const { here, there } = await both()
    here.type('Fix')
    await saved()
    here.type('Fixed it')
    there.type('Fix the login')
    await settle(5_000)
    expect(here.words).toBe(there.words)
    expect(here.words?.split('\n\n').sort()).toEqual([
      'Fix the login',
      'Fixed it',
    ])
  })

  it('takes the start off where words have no spaces between them', async () => {
    const { here, there } = await both()
    here.type('修复登录')
    await saved()
    here.type('修复登录页面')
    there.type('修复登录问题')
    await settle(5_000)
    expect(here.words).toBe(there.words)
    expect(here.words?.split('修复登录')).toHaveLength(2)
  })

  it('keeps both, too, when neither had heard of the other before it saved', async () => {
    const { main, here, own, there } = await both()
    const [wake, wakeToo] = [stall(main.channel()), stall(own.channel())]
    here.type('From here.')
    there.type('From there.')
    await saved()
    wake()
    wakeToo()
    await settle(10_000)
    expect(here.words).toBe(there.words)
    expect(session(SIDE).words).toBe(here.words)
    expect(here.words).toContain('From here.')
    expect(here.words).toContain('From there.')
    expect(server.saves.length).toBeLessThan(8)
  })
})

describe('a save that fails, with the chat open in two windows', () => {
  const failed = async (
    words: string,
    save: typeof server.save = failing(),
  ) => {
    const main = await page()
    const here = main.composer(SIDE)
    const own = await open(main)
    const there = own.composer(SIDE)
    // The chat that moved is through with saving.
    await settle(1_000)
    server.save = save
    here.type(words)
    await saved()
    return { main, here, own, there }
  }
  const both = (words: string, page: Awaited<ReturnType<typeof failed>>) => {
    expect(page.here.words).toBe(words)
    expect(page.there.words).toBe(words)
    expect(session(SIDE).words).toBe(words)
  }
  /** The call fails, and the session has it all the same. */
  const lost = () => {
    server.saved = failing()
    return async () => {}
  }

  it.each([
    ['is not there again after the message went', 'Hello', ''],
    ['is there once when the word goes on', 'Hello wor', 'Hello world'],
    ['stays without a word deleted since', 'Hello secret', 'Hello'],
  ])('%s', async (_what, first, then) => {
    for (const save of [failing, lost]) {
      const pages = await failed(first, save())
      expect(pages.there.words).toBe('')
      if (then === '') pages.here.send()
      else pages.here.type(then)
      await settle(5_000)
      both(then, pages)
      land(SIDE, '')
      for (const close of closing.splice(0)) await close()
    }
  })

  it('is made again by itself, with growing pauses', async () => {
    let tries = 0
    const pages = await failed('Hello', async () => {
      tries += 1
      throw new Error('timed out')
    })
    await settle(60_000)
    expect(tries).toBeGreaterThan(3)
    await settle(60_000)
    expect(tries).toBeLessThan(8)
    expect(pages.there.words).toBe('')
    server.save = async () => {}
    await settle(60_000)
    both('Hello', pages)
  })

  it.each([
    [
      'the sessions are back',
      async (main: Page) => {
        await main.sessions(false)
        await main.sessions()
      },
    ],
    [
      'the connection is back',
      async (main: Page) => {
        for (const state of ['reconnecting', 'connected'])
          await main.connection(state)
      },
    ],
    [
      'the window loses the focus',
      async () => {
        window.dispatchEvent(new Event('blur'))
      },
    ],
    [
      'the page is hidden',
      async () => {
        vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden')
        document.dispatchEvent(new Event('visibilitychange'))
      },
    ],
  ])('is made again at once when %s', async (_when, happens) => {
    const pages = await failed('Hello', failing(4))
    // By now it waits for a while between two of them.
    await settle(10_000)
    server.save = async () => {}
    expect(session(SIDE).words).toBe('')
    await happens(pages.main)
    await settle(100)
    both('Hello', pages)
  })

  it('is not put off by another one that fails', async () => {
    const pages = await failed('Hello', fails)
    // The next try is two seconds after the first.
    await settle(1_000)
    pages.here.type('Hello you')
    await settle(700)
    server.save = async () => {}
    await settle(700)
    both('Hello you', pages)
  })

  it('goes out before the next window is written in', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    here.type('Fix the login.')
    await saved()
    const own = await open(main)
    await settle(1_000)
    here.type('Fix the login. Now.')
    window.dispatchEvent(new Event('blur'))
    await settle()
    expect(own.composer(SIDE).words).toBe('Fix the login. Now.')
  })
})

describe('words that are nowhere else', () => {
  it('are told when the window is closed while it still waits to go', async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    own.composer(A).type('not saved')
    server.save = fails
    // A message in a side chat hangs, and the chat waits for it.
    own.sending(SIDE)
    main.windows.bringBack(A)
    await settle(5_000)
    expect(main.windows.place(A)).toBe('asked')
    own.tab.close()
    await settle()
    expect(here.words).toBe('not saved')
  })

  it('are there once when an older save of theirs lands after the goodbye', async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    const slow = hanging()
    server.save = slow.wait
    own.composer(A).type('Hello wor')
    await saved()
    own.composer(A).type('Hello world')
    // This page can't save it at first, and reads the older one.
    server.save = failing()
    own.tab.close()
    slow.go()
    await settle(5_000)
    expect(here.words).toBe('Hello world')
    expect(session(A).words).toBe('Hello world')
  })

  it('reach the window that has the chat, from an older one that goes', async () => {
    const main = await page()
    const own = await open(main)
    own.composer(A).type('from the older one')
    const newer = await page(A)
    // Before the older one is through with leaving.
    own.tab.close()
    await settle()
    expect(newer.composer(A).words).toBe('from the older one')
    await saved()
    expect(session(A).words).toBe('from the older one')
  })

  it('are kept with a file that only this page has', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    const other = await page()
    server.store = fails
    here.attach('one')
    await saved()
    other.composer(SIDE).type('typed elsewhere')
    await saved()
    expect(here.words).toBe('typed elsewhere')
    expect(here.files).toEqual(['one'])
  })

  it('are joined with a draft that went on without them', async () => {
    const main = await page()
    const own = await open(main)
    const there = own.composer(A)
    there.type('typed there')
    await saved()
    main.returned(A, 'not sent after all')
    await saved()
    expect(there.words).toContain('typed there')
    expect(there.words).toContain('not sent after all')
    expect(session(A).words).toBe(there.words)
  })

  it('stay in the main window as long as one of its files is not stored', async () => {
    const main = await page()
    const here = main.composer(A)
    here.type('look at this')
    server.store = fails
    here.attach('one')
    const popup = new FakeWindow()
    main.tab.open.mockReturnValue(popup)
    main.windows.open(A)
    await settle()
    expect(popup.closed).toBe(true)
    expect(main.windows.notice).toContain('is not stored yet')
    expect(here.words).toBe('look at this')
    expect(here.files).toEqual(['one'])
  })

  it('stay as well while a file is only at its chip any more', async () => {
    // It came with the session, and this page never got its bytes.
    land(A, 'look at this', ['f1'])
    const main = await page()
    const here = main.composer(A)
    server.files.delete('f1')
    here.attach('two')
    await settle(3_000)
    expect(session(A)).toEqual({ words: 'look at this', files: ['s-two'] })
    const popup = new FakeWindow()
    main.tab.open.mockReturnValue(popup)
    main.windows.open(A)
    await settle()
    expect(popup.closed).toBe(true)
    expect(main.windows.notice).toContain('“f1.txt” is not in the draft of')
    // Once the person has seen to it, the chat goes.
    main.api().setDraftAttachments(
      A,
      (main.api().getDraftAttachments(A) ?? []).filter((a) => a.id !== 'f1'),
      { reason: 'remove' },
    )
    const own = await open(main)
    expect(own.composer(A).files).toEqual(['s-two'])
  })

  it('are saved, and the files later, when the session refuses them without a name', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    here.type('look at this')
    let left = 1
    server.save = async () => {
      left -= 1
      if (left >= 0) throw new Error('session/invalid_request: not now')
    }
    here.attach('one')
    await saved()
    // It has the file, so nothing says which one was wrong.
    expect(session(SIDE)).toEqual({ words: 'look at this', files: [] })
    await settle(5_000)
    expect(session(SIDE)).toEqual({ words: 'look at this', files: ['s-one'] })
    expect(here.files).toEqual(['s-one'])
  })

  it('and a file that is, and that the session lost, is stored again', async () => {
    const main = await page()
    const here = main.composer(A)
    here.type('see this')
    here.attach('one')
    await saved()
    expect(session(A).files).toEqual(['s-one'])
    server.files.delete('s-one')
    server.copies = 1
    here.attach('two')
    const own = await open(main)
    expect(own.composer(A).files).toEqual(['s-one-1', 's-two-1'])
    expect(session(A).files).toEqual(['s-one-1', 's-two-1'])
  })
})

describe('a session that cannot be read', () => {
  const unread = async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    own.composer(A).type('newer words')
    await saved()
    server.read = fails
    // Its last news is lost with it.
    land(A, 'newer words, and the last ones')
    await own.crash()
    main.windows.bringBack(A)
    await settle(3_000)
    return { main, here }
  }

  it('has no composer, and nothing is saved over it', async () => {
    const { main, here } = await unread()
    expect(main.windows.place(A)).toBe('unread')
    expect(here.words).toBeNull()
    server.saves.length = 0
    // Without anybody typing: a message fails, a file is stored.
    main.returned(A, 'not sent after all')
    here.attach('one')
    await settle(10_000)
    expect(server.saves).toEqual([])

    server.read = async () => {}
    main.windows.tryAgain(A)
    await saved()
    expect(here.words).toContain('newer words, and the last ones')
    expect(here.words).toContain('not sent after all')
    expect(here.files).toEqual(['s-one'])
    expect(session(A)).toEqual({ words: here.words, files: ['s-one'] })
  })

  it('is the same while the session-manager is away', async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    own.composer(A).type('newer words')
    await saved()
    await main.sessions(false)
    own.tab.close()
    await settle()
    expect(main.windows.place(A)).toBe('unread')
    await main.sessions()
    main.windows.tryAgain(A)
    await settle()
    expect(here.words).toBe('newer words')
  })

  it('is read again when somebody wrote while it was', async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    const line = hanging()
    // What it answers is what the session held when it was asked.
    server.answer = line.wait
    own.tab.close()
    await settle()
    server.answer = async () => {}
    const other = await page()
    other.api().setDraftText(A, 'written meanwhile')
    await saved()
    line.go()
    await settle()
    expect(here.words).toBe('written meanwhile')
  })

  it('is not asked again while it is being asked', async () => {
    const { main, here } = await unread()
    let asked = 0
    const line = hanging()
    server.read = async () => {
      asked += 1
      await line.wait()
    }
    // It tries by itself, and the person does as well.
    await settle(6_000)
    main.windows.tryAgain(A)
    await settle()
    expect(asked).toBe(1)
    line.go()
    await settle()
    expect(here.words).toBe('newer words, and the last ones')
  })

  it('needs no answer once another window says what it holds', async () => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    const line = hanging()
    server.read = async () => {
      await line.wait()
      throw new Error('timed out')
    }
    own.tab.close()
    await settle()
    expect(main.windows.place(A)).toBe('moving')
    const other = await page()
    other.api().setDraftText(A, 'written since')
    await saved()
    line.go()
    await settle()
    expect(main.windows.place(A)).toBe('here')
    expect(here.words).toBe('written since')
  })

  it('gets its composer back by itself once it can', async () => {
    const { main, here } = await unread()
    server.read = async () => {}
    await settle(60_000)
    expect(main.windows.place(A)).toBe('here')
    expect(here.words).toBe('newer words, and the last ones')
  })

  it('does not keep another window from closing that only heard of it', async () => {
    const main = await page()
    const first = await open(main)
    const second = await open(main, SIDE)
    for (const each of [main, second]) await each.sessions(false)
    first.composer(A).type('not saved')
    first.tab.close()
    await settle()
    for (const each of [main, second]) await each.sessions()
    await settle(1_000)
    expect(main.windows.place(A)).toBe('here')
    expect(main.composer(A).words).toBe('not saved')
    main.windows.bringBack(SIDE)
    await settle(1_000)
    expect(second.tab.closed).toBe(true)
    expect(main.windows.place(SIDE)).toBe('here')
  })

  it('is known all the same when another window has saved it', async () => {
    const { main, here } = await unread()
    const other = await page()
    // It waits for a window that might have the chat.
    await settle(1_100)
    other.composer(A).type('written since')
    await saved()
    expect(main.windows.place(A)).toBe('here')
    expect(here.words).toBe('written since')
  })

  it('is asked twice before anybody is bothered', async () => {
    const main = await page()
    const own = await open(main)
    let lost = 1
    server.read = async () => {
      lost -= 1
      if (lost >= 0) throw new Error('timed out')
    }
    own.tab.close()
    await settle()
    expect(main.windows.place(A)).toBe('here')
  })
})

describe('a window closed with something unsaved, while', () => {
  const once = (what: 'read' | 'save', times: number) => () => {
    let left = times
    server[what] = async () => {
      left -= 1
      if (left >= 0) throw new Error('timed out')
    }
  }
  const failures = {
    'one read': once('read', 1),
    'two reads': once('read', 2),
    'one save': once('save', 1),
  }
  const contents = ['words', 'files', 'both'] as const
  const table = Object.keys(failures).flatMap((failure) =>
    contents.map((content) => [failure, content] as const),
  )
  it.each(table)('%s fails, loses no %s', async (failure, content) => {
    land(A, 'hello', ['f1'])
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    const there = own.composer(A)
    if (content !== 'files') there.type('goodbye')
    if (content !== 'words')
      own.api().setDraftAttachments(A, [
        ...(own.api().getDraftAttachments(A) ?? []),
        {
          id: 'f2',
          attachmentId: 'f2',
          name: 'f2.txt',
          size: 5,
          type: 'text/plain',
        },
      ])
    server.files.add('f2')
    failures[failure as keyof typeof failures]()
    own.tab.close()
    await settle()
    main.windows.tryAgain(A)
    await settle()
    const words = content === 'files' ? 'hello' : 'goodbye'
    const files = content === 'words' ? ['f1'] : ['f1', 'f2']
    expect(here.words).toBe(words)
    expect(here.files).toEqual(files)
    // Whatever failed before: all of it gets to the session by itself.
    await settle(10_000)
    expect(session(A)).toEqual({ words, files })
  })
})

describe('a file that is stored after its words were saved', () => {
  const stored = async () => {
    const main = await page()
    const here = main.composer(SIDE)
    const slow = hanging()
    server.store = slow.wait
    here.attach('one')
    here.type('look at this')
    await saved()
    expect(session(SIDE)).toEqual({ words: 'look at this', files: [] })
    server.save = fails
    slow.go()
    await saved()
    expect(session(SIDE).files).toEqual([])
    return main
  }
  const whole = { words: 'look at this', files: ['s-one'] }

  it('gets to the session although its own save failed', async () => {
    await stored()
    server.save = async () => {}
    await settle(5_000)
    expect(session(SIDE)).toEqual(whole)
  })

  it('is left to another page when this one closes before', async () => {
    const other = await page()
    const main = await stored()
    main.tab.close()
    server.save = async () => {}
    await settle(5_000)
    expect(other.composer(SIDE).files).toEqual(['s-one'])
    expect(session(SIDE)).toEqual(whole)
  })

  it('keeps the chat in its window as long as it is in no draft', async () => {
    const main = await stored()
    await expect(main.api().saveDrafts()).rejects.toThrow('could not be saved')
  })
})

describe('without a connection', () => {
  it.each([
    ['a call that was under way', 0],
    ['words written since', 1_000],
  ])(
    'for longer than a call may take, and back: %s is saved without a key',
    async (_what, before) => {
      const main = await page()
      const here = main.composer(SIDE)
      if (before === 0) {
        server.save = () => new Promise(() => {})
        here.type('written offline')
        await saved()
        server.save = async () => {}
      }
      server.offline = true
      await main.connection('reconnecting')
      here.type('written offline')
      await settle(40_000)
      expect(session(SIDE).words).toBe('')
      server.offline = false
      await main.connection('connected')
      await settle(100)
      expect(session(SIDE).words).toBe('written offline')
    },
  )

  it('or without a session-manager words and files are saved once it is back', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    await main.sessions(false)
    here.type('written meanwhile')
    here.attach('one')
    await settle(5_000)
    await main.sessions()
    await settle(5_000)
    expect(session(SIDE)).toEqual({
      words: 'written meanwhile',
      files: ['s-one'],
    })
  })

  it('or without a session-manager nothing is called for nothing', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    // Under way when it goes away, and refused then.
    server.save = () =>
      new Promise((_resolve, reject) => {
        const gone = Object.assign(new Error('Function not found'), {
          code: 'function_not_found',
        })
        setTimeout(() => reject(gone), 2_000)
      })
    here.type('Hello')
    await saved()
    await main.sessions(false)
    await settle(2_000)
    const { tries, reads } = server
    await settle(300_000)
    expect([server.tries, server.reads]).toEqual([tries, reads])
    server.save = async () => {}
    await main.sessions()
    await settle(1_000)
    expect(session(SIDE).words).toBe('Hello')
  })
})

describe('a save that takes long', () => {
  it('goes out when the line is slow, and is told then', async () => {
    const main = await page()
    const other = await page()
    const line = hanging()
    server.save = line.wait
    main.composer(SIDE).type('written offline')
    await settle(10_000)
    expect(session(SIDE).words).toBe('')
    line.go()
    await settle()
    expect(session(SIDE).words).toBe('written offline')
    expect(other.composer(SIDE).words).toBe('written offline')
  })

  it('is made again when another one may have come after it', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    const other = await page()
    const line = hanging()
    server.saved = line.wait
    here.type('hello and more')
    // The session has it, and the answer is on its way.
    await saved()
    server.saved = async () => {}
    other.composer(SIDE).type('hello')
    await saved()
    // Nobody else is left to notice.
    other.tab.close()
    line.go()
    await settle(5_000)
    expect(here.words).toBe('hello and more')
    expect(session(SIDE).words).toBe('hello and more')
  })

  it('does not undo what was read meanwhile', async () => {
    const main = await page()
    const here = main.composer(A)
    const line = hanging()
    server.save = line.wait
    here.type('hello')
    await saved()
    server.save = async () => {}
    const own = await page(A)
    land(A, 'hello and more')
    await own.crash()
    main.windows.bringBack(A)
    await settle(3_000)
    line.go()
    await settle(5_000)
    expect(here.words).toBe('hello and more')
    expect(session(A).words).toBe('hello and more')
  })
})

describe('a window that was stopped while the main one went on', () => {
  it.each([
    ['at once', 0],
    ['after a while', 60_000],
  ])('adds what it had when it wakes up %s', async (_when, wait) => {
    const main = await page()
    const here = main.composer(A)
    const own = await open(main)
    const wake = stall(own.channel())
    // Stopped before its words got anywhere.
    const line = hanging()
    server.save = async (text) => {
      if (text === 'from the stopped window') await line.wait()
    }
    own.composer(A).type('from the stopped window')
    main.windows.bringBack(A)
    await settle(2_010)
    here.type('from the main one')
    await saved()
    await settle(wait)
    line.go()
    wake()
    await settle(5_000)
    expect(own.tab.closed).toBe(true)
    expect(here.words).toContain('from the stopped window')
    expect(here.words).toContain('from the main one')
    expect(session(A).words).toBe(here.words)
  })
})

it('a composer shows what is saved elsewhere, also if the list had it before', async () => {
  land(SIDE, 'old words')
  const main = await page()
  const here = main.composer(SIDE)
  const other = await page()
  expect(here.words).toBe('old words')
  // The list is read again after the connection was lost. It says it first.
  const line = hanging()
  server.saved = line.wait
  other.composer(SIDE).type('new words')
  await saved()
  for (const state of ['reconnecting', 'connected'])
    await main.connection(state)
  expect(main.api().getDraftText(SIDE)).toBe('new words')
  line.go()
  await settle()
  expect(here.words).toBe('new words')
})

it('what is no news of a draft is left alone', async () => {
  const main = await page()
  const here = main.composer(SIDE)
  here.type('mine')
  await saved()
  const good = {
    id: SIDE,
    page: 'zz',
    n: 1,
    since: 0,
    heard: {},
    text: 'theirs',
    files: [],
    over: { text: 'mine' },
    savedAt: Date.now(),
  }
  const line = new FakeChannel()
  for (const bad of [
    null,
    'news',
    {},
    { ...good, text: 1 },
    { ...good, heard: null },
    { ...good, files: [{}] },
    { ...good, over: undefined },
    { ...good, over: { text: 'mine', attachmentIds: 'f1' } },
    { ...good, maybe: [null] },
    { ...good, savedAt: 'now' },
  ])
    line.postMessage({ type: 'draft', news: bad })
  for (const bad of [null, 'draft', {}]) line.postMessage(bad)
  await settle()
  expect(here.words).toBe('mine')
  line.postMessage({ type: 'draft', news: good })
  await settle()
  expect(here.words).toBe('theirs')
})

describe('what another device did', () => {
  /** What the chat does when it opens: its files get their bytes. */
  const opens = (page: Page, id: string) =>
    page.api().setDraftAttachments(
      id,
      (page.api().getDraftAttachments(id) ?? []).map((chip) => ({
        ...chip,
        file: new File(['x'], chip.name),
      })),
      { reason: 'hydrate' },
    )
  const readsTheList = async (page: Page) => {
    for (const state of ['reconnecting', 'connected'])
      await page.connection(state)
  }

  it('is not undone by a page where nobody wrote: a message sent there', async () => {
    land(SIDE, 'look at this', ['f1'])
    const main = await page()
    main.composer(SIDE)
    opens(main, SIDE)
    land(SIDE, '', [])
    await readsTheList(main)
    window.dispatchEvent(new Event('blur'))
    await settle(5_000)
    expect(server.saves).toEqual([])
    expect(session(SIDE)).toEqual({ words: '', files: [] })
    // Nor does it say anything when it is closed.
    const other = await page()
    main.tab.close()
    await settle(5_000)
    expect(server.saves).toEqual([])
    expect(other.composer(SIDE).words).toBe('')
  })

  it('nor half a sentence it read there', async () => {
    land(SIDE, 'look', ['f1'])
    const main = await page()
    main.composer(SIDE)
    opens(main, SIDE)
    land(SIDE, 'look at th')
    await readsTheList(main)
    land(SIDE, 'look at the second one')
    window.dispatchEvent(new Event('blur'))
    await settle(5_000)
    expect(session(SIDE).words).toBe('look at the second one')
  })

  it('stays beside a file added here whose save got no answer', async () => {
    land(SIDE, 'look', ['f1'])
    const main = await page()
    const here = main.composer(SIDE)
    opens(main, SIDE)
    // Half a sentence is what the list has of it by now.
    land(SIDE, 'look at th')
    await readsTheList(main)
    server.save = fails
    here.attach('two')
    await saved()
    land(SIDE, 'look at the second one')
    server.save = async () => {}
    await settle(10_000)
    expect(session(SIDE)).toEqual({
      words: 'look at the second one',
      files: ['f1', 's-two'],
    })
    expect(here.words).toBe('look at the second one')
  })

  it('stays where a save here landed without an answer', async () => {
    const main = await page()
    const here = main.composer(SIDE)
    server.saved = failing()
    here.type('Hello')
    await saved()
    land(SIDE, 'Hello from the phone')
    await settle(5_000)
    expect(here.words).toBe('Hello from the phone')
    expect(session(SIDE).words).toBe('Hello from the phone')
  })

  it('also when the chat goes to a window of its own right then', async () => {
    const main = await page()
    main.composer(A).type('Hello')
    server.saved = failing()
    await saved()
    land(A, 'Hello from the phone')
    const own = await open(main)
    expect(own.composer(A).words).toBe('Hello from the phone')
  })

  it('needs no look after a plain refusal', async () => {
    const main = await page()
    let left = 1
    server.save = async () => {
      left -= 1
      if (left >= 0) throw new Error('session/storage: the disk is full')
    }
    main.composer(SIDE).type('Hello')
    await settle(5_000)
    expect(session(SIDE).words).toBe('Hello')
    expect(server.reads).toBe(0)
  })

  it('counts: a message sent there does not come back', async () => {
    const main = await page()
    const here = main.composer(A)
    here.type('question?')
    await saved()
    // Sent from a phone, which no window here hears of.
    land(A, '')
    const late = await page()
    late.composer(A).type('something new')
    await saved()
    expect(here.words).toBe('something new')
    expect(session(A).words).toBe('something new')
  })
})
