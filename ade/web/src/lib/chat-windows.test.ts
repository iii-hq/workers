import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { ChatWindowTarget } from './chat-window-target'
import { CHAT_WINDOW_BLOCKED, ChatWindows } from './chat-windows'
import {
  channels,
  FakeChannel,
  FakeWindow,
  localStorage,
  stall,
  storage,
} from './chat-windows.testkit'

/**
 * Where a chat is, and who may have it. What happens to its words meanwhile
 * is in `chat-windows.drafts.test.ts`, with the real stores.
 */

const ID = 'team/a::1'
const ADDRESS = 'http://ade.test/?x=1#/chat/team%2Fa%3A%3A1'
const OTHER = 'http://ade.test/#/chat/b'

const pages: (() => void)[] = []

/** A page of the app; what it does with drafts is only noted down. */
function page(
  own: string | null,
  browserWindow = new FakeWindow('', 'http://ade.test/?x=1#/'),
  { channel = true } = {},
) {
  const shown: ChatWindowTarget[] = []
  const became: [string, ChatWindowTarget | undefined][] = []
  const beside = {
    /** An editor beside the chat has changes. */
    unsaved: false,
    /** What is still on its way there, by chat or in the whole page. */
    underWay: async (_chat?: string) => {},
    read: vi.fn(async (_id: string) => {}),
    leaveDrafts: vi.fn(),
  }
  let line: FakeChannel | null = null
  const windows = new ChatWindows({
    own,
    window: browserWindow as unknown as Window,
    openChannel: () => {
      if (channel) line = new FakeChannel()
      return line as unknown as BroadcastChannel | null
    },
    become: (hash, next) => became.push([hash, next]),
  })
  const stop = windows.start({
    show: (target) => shown.push(target),
    hasUnsavedWork: () => beside.unsaved,
    nothingUnderWay: (chat) => beside.underWay(chat),
    connectDrafts: () => () => {},
    heardDraft: () => {},
    readDraft: beside.read,
    leaveDrafts: beside.leaveDrafts,
  })
  pages.push(stop)
  return {
    windows,
    shown,
    became,
    beside,
    stop,
    window: browserWindow,
    get channel() {
      if (!line) throw new Error('no channel')
      return line
    },
  }
}

/** The browser gives `main` a new window for the chat, which then boots. */
function openedFrom(main: ReturnType<typeof page>) {
  const popup = new FakeWindow(`iii-chat-${ID}`)
  popup.opener = main.window
  main.window.open.mockReturnValue(popup)
  main.windows.open(ID)
  return popup
}
const settle = (ms = 10) => vi.advanceTimersByTimeAsync(ms)

let seed = 0
beforeEach(() => {
  vi.useFakeTimers()
  // Windows of one moment are told apart too; here they open one by one.
  vi.spyOn(Math, 'random').mockImplementation(() => {
    seed += 1
    return seed / 1_000
  })
  channels.clear()
  storage.clear()
  vi.stubGlobal('window', { localStorage })
})
afterEach(() => {
  for (const stop of pages.splice(0)) stop()
  vi.useRealTimers()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

/** A main window and the chat's own, opened from it. */
async function pair() {
  const main = page(null)
  const popup = openedFrom(main)
  await settle()
  const own = page(ID, popup)
  await settle()
  return { main, own, popup }
}
const failing = (why: string) => async () => {
  throw new Error(why)
}
/** Under way until the test says how it ended. */
function hanging() {
  const end = { well: () => {}, badly: (_error: Error) => {} }
  const wait = () =>
    new Promise<void>((resolve, reject) => {
      end.well = resolve
      end.badly = reject
    })
  return { wait, end }
}

describe('opening a chat in its own window', () => {
  it('opens inside the click, and sets the address once everything is saved', async () => {
    const main = page(null)
    const { wait, end } = hanging()
    const asked = vi.fn(wait)
    main.beside.underWay = asked
    const popup = openedFrom(main)
    // Before anything is awaited: later the browser blocks it.
    expect(main.window.open).toHaveBeenCalledWith(
      '',
      `iii-chat-${ID}`,
      'popup=yes,width=1080,height=800',
    )
    expect(main.windows.place(ID)).toBe('opening')
    await settle()
    expect(asked).toHaveBeenCalledWith(ID)
    expect(popup.location.href).toBe('about:blank')
    end.well()
    await settle()
    expect(popup.location.href).toBe(ADDRESS)

    page(ID, popup)
    await settle()
    expect(main.windows.place(ID)).toBe('away')
    expect(main.windows.place('another')).toBe('here')
  })

  it('says so when the browser blocks it, and the chat stays', async () => {
    const main = page(null)
    main.window.open.mockReturnValue(null)
    main.windows.open(ID)
    await settle()
    expect(main.windows.notice).toBe(CHAT_WINDOW_BLOCKED)
    expect(main.windows.place(ID)).toBe('here')
  })

  it.each([
    [
      'its draft could not be saved',
      (main: ReturnType<typeof page>) => {
        main.beside.underWay = failing('disk full')
      },
    ],
    [
      'the browser refuses the address',
      (_main: ReturnType<typeof page>, popup: FakeWindow) => {
        popup.location.replace = failing('disk full')
      },
    ],
  ])('closes the window again when %s', async (_what, fail) => {
    const main = page(null)
    const popup = new FakeWindow(`iii-chat-${ID}`)
    if (_what === 'the browser refuses the address')
      popup.location.replace = () => {
        throw new Error('disk full')
      }
    else fail(main, popup)
    main.window.open.mockReturnValue(popup)
    main.windows.open(ID)
    await settle()
    expect(popup.closed).toBe(true)
    expect(main.windows.place(ID)).toBe('here')
    expect(main.windows.notice).toContain('disk full')
  })

  it.each([
    [
      'is saved after all',
      (end: ReturnType<typeof hanging>['end']) => end.well(),
    ],
    [
      'could not be saved',
      (end: ReturnType<typeof hanging>['end']) => end.badly(new Error('full')),
    ],
  ])(
    'leaves it to a window opened by its address meanwhile, when it %s',
    async (_what, finish) => {
      const main = page(null)
      const { wait, end } = hanging()
      main.beside.underWay = wait
      const popup = openedFrom(main)
      await settle()
      const own = page(ID, new FakeWindow('', ADDRESS))
      main.beside.underWay = async () => {}
      await settle()
      finish(end)
      await settle()
      expect(popup.closed).toBe(true)
      expect(main.windows.place(ID)).toBe('away')
      expect(own.windows.place(ID)).toBe('here')
    },
  )

  it('only brings the window to the front the second time', async () => {
    const { main, popup } = await pair()
    const { href } = popup.location
    main.windows.open(ID)
    await settle()
    expect(popup.focus).toHaveBeenCalledOnce()
    expect(popup.location.href).toBe(href)
    expect(main.windows.place(ID)).toBe('away')
  })

  it('takes the chat back when the window was closed before it loaded', async () => {
    const main = page(null)
    const popup = openedFrom(main)
    await settle()
    popup.closed = true
    await settle(500)
    expect(main.windows.place(ID)).toBe('here')
  })
})

describe('while a chat is in its own window', () => {
  it('is known to a main window that opens later', async () => {
    await pair()
    const late = page(null)
    await settle()
    expect(late.windows.place(ID)).toBe('away')
  })

  it('stays when the main window closes', async () => {
    const { main, own, popup } = await pair()
    main.window.close()
    main.stop()
    await settle(5_000)
    expect(popup.closed).toBe(false)
    expect(own.windows.place(ID)).toBe('here')
  })

  it('goes to a second window for the same chat, and the first one closes', async () => {
    const { main, popup } = await pair()
    const second = page(ID, new FakeWindow('', ADDRESS))
    await settle()
    expect(popup.closed).toBe(true)
    expect(second.windows.left).toBe(false)
    expect(second.windows.place(ID)).toBe('here')
    expect(main.windows.place(ID)).toBe('away')
  })

  it('stays in the newer one when both hear of each other at once', async () => {
    const one = page(ID, new FakeWindow('', ADDRESS))
    const let1 = stall(one.channel)
    const two = page(ID, new FakeWindow('', ADDRESS))
    // As if both had said so in the same moment.
    one.channel.postMessage({ type: 'start', id: ID, from: '0' })
    let1()
    await settle()
    expect(one.window.closed).toBe(true)
    expect(two.window.closed).toBe(false)
  })
})

describe('a chat coming back', () => {
  it('returns on Bring back here, once its session is read', async () => {
    const { main, popup } = await pair()
    const { wait, end } = hanging()
    main.beside.read.mockImplementation(wait)
    main.windows.bringBack(ID)
    expect(main.windows.place(ID)).toBe('asked')
    await settle()
    expect(popup.closed).toBe(true)
    expect(main.windows.place(ID)).toBe('moving')
    end.well()
    await settle()
    expect(main.windows.place(ID)).toBe('here')
  })

  it('has no composer while the session cannot be read, but a way to try again', async () => {
    const { main, popup } = await pair()
    main.beside.read.mockImplementation(failing('timed out'))
    popup.close()
    await settle()
    expect(main.windows.place(ID)).toBe('unread')
    main.windows.tryAgain(ID)
    await settle()
    expect(main.windows.place(ID)).toBe('unread')
    // Nor when it can't go to a window of its own either.
    main.beside.underWay = failing('nothing is read')
    openedFrom(main)
    await settle()
    expect(main.windows.place(ID)).toBe('unread')
    main.beside.read.mockImplementation(async () => {})
    main.windows.tryAgain(ID)
    await settle()
    expect(main.windows.place(ID)).toBe('here')
  })

  it('has none either after its window tried to go and could not', async () => {
    const { main, own, popup } = await pair()
    // It was in an older window before, which is gone; its session is not read.
    own.channel.onmessage?.({
      data: { type: 'kept', id: ID, from: '0', reason: 'made up' },
    })
    own.beside.unsaved = true
    own.beside.read.mockImplementation(failing('timed out'))
    own.channel.onmessage?.({ data: { type: 'gone', id: ID, from: '0' } })
    await settle()
    expect(own.windows.place(ID)).toBe('unread')
    main.windows.bringBack(ID)
    await settle()
    expect(popup.closed).toBe(false)
    expect(own.windows.place(ID)).toBe('unread')
  })

  it('counts a window that does not answer as gone after two seconds', async () => {
    const { main, own } = await pair()
    own.stop()
    main.windows.bringBack(ID)
    await settle(1_900)
    expect(main.windows.place(ID)).toBe('asked')
    await settle(200)
    expect(main.windows.place(ID)).toBe('here')
  })

  it('and one that dies after its first answer a few seconds later', async () => {
    const { main, own } = await pair()
    own.beside.underWay = hanging().wait
    main.windows.bringBack(ID)
    await settle(500)
    own.stop()
    await settle(3_500)
    expect(main.windows.place(ID)).toBe('here')
  })

  it('waits as long as the window says that it is still at it', async () => {
    const { main, own, popup } = await pair()
    const { wait, end } = hanging()
    own.beside.underWay = wait
    main.windows.bringBack(ID)
    await settle(60_000)
    expect(main.windows.place(ID)).toBe('asked')
    end.well()
    await settle()
    expect(popup.closed).toBe(true)
    expect(main.windows.place(ID)).toBe('here')
  })

  it('stays in its window when something there could not be saved', async () => {
    const { main, own, popup } = await pair()
    own.beside.underWay = failing('disk full')
    main.windows.bringBack(ID)
    await settle(5_000)
    expect(popup.closed).toBe(false)
    expect(main.windows.place(ID)).toBe('away')
    expect(main.windows.notice).toContain('disk full')
    expect(own.windows.place(ID)).toBe('here')
    expect(own.windows.notice).toContain('disk full')
    // And it can be tried again.
    own.beside.underWay = async () => {}
    main.windows.bringBack(ID)
    await settle()
    expect(main.windows.place(ID)).toBe('here')
  })

  it('stays in its window while a page beside it has unsaved work', async () => {
    const { main, own, popup } = await pair()
    own.beside.unsaved = true
    main.windows.bringBack(ID)
    await settle(5_000)
    own.windows.closeWindow()
    expect(popup.closed).toBe(false)
    expect(own.windows.left).toBe(false)
    expect(main.windows.place(ID)).toBe('away')
    expect(main.windows.notice).toContain('Save or discard')
    // Not stuck: it goes once that is done.
    own.beside.unsaved = false
    void own.windows.returnToMain()
    await settle(1_000)
    expect(popup.closed).toBe(true)
  })

  it('also when that work begins while it waits', async () => {
    const { main, own, popup } = await pair()
    const { wait, end } = hanging()
    own.beside.underWay = wait
    main.windows.bringBack(ID)
    await settle()
    own.beside.unsaved = true
    end.well()
    await settle()
    expect(popup.closed).toBe(false)
    expect(main.windows.place(ID)).toBe('away')
  })

  it('returns when its window is closed, where it was', async () => {
    const { main, own, popup } = await pair()
    popup.close()
    expect(own.beside.leaveDrafts).toHaveBeenCalledOnce()
    await settle()
    expect(main.windows.place(ID)).toBe('here')
    expect(main.shown).toEqual([])
  })

  it('shows in the main window on Return to main window', async () => {
    const { main, own, popup } = await pair()
    void own.windows.returnToMain()
    await settle(1_000)
    expect(popup.closed).toBe(true)
    expect(main.shown).toEqual([{ kind: 'chat', id: ID }])
    expect(main.window.focus).toHaveBeenCalled()
  })

  it('becomes the main window where there is none', async () => {
    const own = page(ID, new FakeWindow('', ADDRESS))
    void own.windows.returnToMain()
    await settle(1_000)
    expect(own.became).toEqual([['#/', { kind: 'chat', id: ID }]])
  })

  it('says it is done in a window the browser will not close', async () => {
    const tab = new FakeWindow('', ADDRESS)
    tab.closable = false
    const main = page(null)
    const own = page(ID, tab)
    await settle()
    main.windows.bringBack(ID)
    await settle()
    expect(own.windows.left).toBe(true)
    expect(main.windows.place(ID)).toBe('here')
    // It answers for the chat no more.
    const late = page(null)
    await settle()
    expect(late.windows.place(ID)).toBe('here')
  })
})

describe('a window that was stopped and wakes up', () => {
  it('goes when the main window has the chat by then', async () => {
    const { main, own, popup } = await pair()
    const wake = stall(own.channel)
    main.windows.bringBack(ID)
    await settle(2_010)
    expect(main.windows.place(ID)).toBe('here')
    wake()
    await settle(1_000)
    expect(popup.closed).toBe(true)
    expect(main.windows.place(ID)).toBe('here')
  })

  it('stays when nobody is there any more', async () => {
    const { main, own, popup } = await pair()
    const wake = stall(own.channel)
    main.windows.bringBack(ID)
    await settle(2_010)
    main.stop()
    wake()
    await settle(2_000)
    // Asked before it was taken: gone for good only if somebody has it.
    expect(popup.closed).toBe(false)
    expect(own.windows.place(ID)).toBe('here')
  })
})

describe('two windows with the same chat that both cannot go', () => {
  const both = async () => {
    const { main, own, popup } = await pair()
    own.beside.unsaved = true
    const second = page(ID, new FakeWindow('', ADDRESS))
    second.beside.unsaved = true
    const said: { type: string }[] = []
    const tap = new FakeChannel()
    tap.onmessage = ({ data }) => said.push(data as { type: string })
    await settle(60_000)
    return { main, own, popup, second, said }
  }

  it('say so once: the older one keeps it, the other says what it still has', async () => {
    const { main, own, second, said } = await both()
    expect(said.filter(({ type }) => type === 'kept')).toHaveLength(1)
    expect(own.windows.place(ID)).toBe('here')
    expect(second.windows.place(ID)).toBe('away')
    expect(second.windows.note(ID)).toContain('Save or discard')
    expect(main.windows.place(ID)).toBe('away')
  })

  it('the newer one has it once the older one went', async () => {
    const { main, own, popup, second } = await both()
    own.beside.unsaved = false
    popup.close()
    await settle()
    expect(second.windows.place(ID)).toBe('here')
    expect(main.windows.place(ID)).toBe('away')
    second.beside.unsaved = false
    main.windows.bringBack(ID)
    await settle()
    expect(main.windows.place(ID)).toBe('here')
  })

  it('the newer one just closes when it has nothing of its own', async () => {
    const { main, own, popup } = await pair()
    own.beside.unsaved = true
    const second = page(ID, new FakeWindow('', ADDRESS))
    await settle()
    expect(popup.closed).toBe(false)
    expect(second.window.closed).toBe(true)
    expect(own.windows.place(ID)).toBe('here')
    // The main window follows the one that is left.
    expect(main.windows.place(ID)).toBe('away')
    own.beside.unsaved = false
    popup.close()
    await settle()
    expect(main.windows.place(ID)).toBe('here')
  })

  it('an older one is not moved by what a newer one says', async () => {
    const { main, own, popup } = await pair()
    const newer = { type: 'kept', id: ID, from: 'zz', reason: 'made up' }
    new FakeChannel().postMessage(newer)
    await settle()
    expect(own.windows.place(ID)).toBe('here')
    // Nor is the main window: it waits for the older one.
    popup.close()
    own.stop()
    await settle()
    expect(main.windows.place(ID)).toBe('here')
  })

  it('the newer one hears so while it tries to go itself, and cannot', async () => {
    const own = page(ID, new FakeWindow('', ADDRESS))
    page(null)
    const { wait, end } = hanging()
    own.beside.underWay = wait
    void own.windows.returnToMain()
    await settle(1_000)
    own.beside.underWay = failing('a file is not stored')
    own.channel.onmessage?.({
      data: { type: 'kept', id: ID, from: '0', reason: 'made up' },
    })
    end.badly(new Error('a file is not stored'))
    await settle()
    expect(own.windows.place(ID)).toBe('away')
    expect(own.windows.note(ID)).toContain('a file is not stored')
  })

  it('both asked at once, the older one keeps it as well', async () => {
    const { main, own, second } = await both()
    main.windows.bringBack(ID)
    await settle(5_000)
    expect(main.windows.place(ID)).toBe('away')
    expect(own.windows.place(ID)).toBe('here')
    expect(second.windows.place(ID)).toBe('away')
  })
})

describe('a main window that starts while the chat is in its own', () => {
  it('never has the chat to itself, not even before anybody answers', async () => {
    const { main } = await pair()
    main.stop()
    const late = page(null)
    // Nothing awaited: this is what the page draws first.
    expect(late.windows.place(ID)).toBe('moving')
    expect(late.windows.place('another')).toBe('here')
    await settle()
    expect(late.windows.place(ID)).toBe('away')
  })

  it('has it after a second when that window crashed, and right away next time', async () => {
    const { own } = await pair()
    own.stop()
    const late = page(null)
    await settle(1_010)
    expect(late.windows.place(ID)).toBe('here')
    expect(page(null).windows.place(ID)).toBe('here')
  })

  it('has it right away once the window was closed', async () => {
    const { popup } = await pair()
    popup.close()
    await settle()
    expect(page(null).windows.place(ID)).toBe('here')
  })
})

describe('smaller things', () => {
  it('ignores a second click while the window is on its way', async () => {
    const main = page(null)
    openedFrom(main)
    main.windows.open(ID)
    await settle()
    expect(main.window.open).toHaveBeenCalledOnce()
  })

  it('gives up a window that shows nothing for half a minute', async () => {
    const main = page(null)
    const popup = openedFrom(main)
    await settle(29_000)
    expect(main.windows.place(ID)).toBe('opening')
    await settle(2_000)
    expect(popup.closed).toBe(true)
    expect(main.windows.place(ID)).toBe('here')
    expect(main.windows.notice).toContain('did not open')
  })

  it('takes its name off a window that is done', async () => {
    const { main, popup } = await pair()
    popup.closable = false
    main.windows.bringBack(ID)
    await settle()
    expect(popup.name).toBe('')
  })

  it('reloads when it comes back from the page cache', async () => {
    const { popup } = await pair()
    popup.dispatchEvent(
      Object.assign(new Event('pageshow'), { persisted: false }),
    )
    expect(popup.reload).not.toHaveBeenCalled()
    popup.dispatchEvent(
      Object.assign(new Event('pageshow'), { persisted: true }),
    )
    expect(popup.reload).toHaveBeenCalledOnce()
  })

  it('brings a chat that has its own window to the front, for a link too', async () => {
    const { popup } = await pair()
    const other = page('b', new FakeWindow('', OTHER))
    await settle()
    other.window.open.mockReturnValue(popup)
    void other.windows.goTo({ kind: 'chat', id: ID })
    await settle(1_000)
    expect(popup.focus).toHaveBeenCalledOnce()
    expect(popup.location.href).toBe(ADDRESS)
    expect(other.became).toEqual([])

    // A link to a message of it goes to that message there.
    void other.windows.goTo({ kind: 'chat', id: ID, entryId: 'e_2' })
    await settle(1_000)
    expect(popup.focus).toHaveBeenCalledTimes(2)
    expect(popup.location.hash).toBe('#/chat/team%2Fa%3A%3A1?message=e_2')
  })

  it('opens a new window for the chat at its message', async () => {
    const main = page(null)
    const popup = new FakeWindow(`iii-chat-${ID}`)
    main.window.open.mockReturnValue(popup)
    main.windows.open(ID, 'e_2')
    await settle()
    expect(popup.location.href).toBe(`${ADDRESS}?message=e_2`)
  })

  it('leaves a chat to the window that took it again while it was read', async () => {
    const { main, popup } = await pair()
    const { wait, end } = hanging()
    main.beside.read.mockImplementation(wait)
    popup.close()
    await settle()
    const again = page(ID, new FakeWindow('', ADDRESS))
    await settle()
    end.well()
    await settle()
    expect(main.windows.place(ID)).toBe('away')
    expect(again.windows.place(ID)).toBe('here')
  })

  it('shows only what makes sense', async () => {
    const { main } = await pair()
    const channel = [...channels][0] as FakeChannel
    const sent: { type: string; from?: string }[] = []
    const tap = new FakeChannel()
    tap.onmessage = ({ data }) => sent.push(data as never)
    tap.postMessage({ type: 'who-is-main', from: 'tap' })
    await settle()
    const to = sent.find((m) => m.type === 'main')?.from
    for (const target of [null, 'x', { kind: 'screen', screen: 'nowhere' }])
      channel.onmessage?.({ data: { type: 'show', to, target } })
    expect(main.shown).toEqual([])
    const target = { kind: 'screen', screen: 'workers', search: 'shell' }
    channel.onmessage?.({ data: { type: 'show', to, target } })
    expect(main.shown).toEqual([target])
  })

  it('brings only the chosen main window to the front', async () => {
    const { main, own } = await pair()
    const other = page(null)
    await settle()
    other.window.dispatchEvent(new Event('focus'))
    void own.windows.goTo({ kind: 'chat', id: 'x' })
    await settle(1_000)
    expect(other.shown).toEqual([{ kind: 'chat', id: 'x' }])
    expect(main.window.focus).not.toHaveBeenCalled()
    await settle(10)
    main.window.dispatchEvent(new Event('focus'))
    void own.windows.goTo({ kind: 'chat', id: 'y' })
    await settle(1_000)
    // Itself, and the window it opened.
    expect(main.window.focus).toHaveBeenCalledTimes(2)
  })
})

describe('what belongs in the main window', () => {
  it('opens in the main window used last, and this one stays', async () => {
    const { main, own, popup } = await pair()
    const other = page(null)
    await settle(10)
    main.window.dispatchEvent(new Event('focus'))
    void own.windows.goTo({ kind: 'chat', id: 'other' })
    void settle(1_000)
    await settle(1_000)
    expect(main.shown).toEqual([{ kind: 'chat', id: 'other' }])
    expect(other.shown).toEqual([])
    expect(popup.closed).toBe(false)
    expect(own.became).toEqual([])
  })

  it('opens here with no main window: a chat and a dialog in place, a page beside', async () => {
    const own = page(ID, new FakeWindow('', ADDRESS))
    void own.windows.goTo({ kind: 'screen', screen: 'workers' })
    await settle(1_000)
    expect(own.shown).toEqual([{ kind: 'screen', screen: 'workers' }])
    expect(own.became).toEqual([])
    void own.windows.goTo({ kind: 'chat', id: 'x/y' })
    await settle(1_000)
    expect(own.became).toEqual([['#/chat/x%2Fy', undefined]])

    const second = page('b', new FakeWindow('', OTHER))
    void second.windows.goTo({ kind: 'dialog', dialog: 'new-chat' })
    await settle(1_000)
    expect(second.became).toEqual([
      ['#/', { kind: 'dialog', dialog: 'new-chat' }],
    ])
  })

  it('works alone where windows cannot talk to each other', async () => {
    const own = page(ID, new FakeWindow('', ADDRESS), { channel: false })
    void own.windows.goTo({ kind: 'chat', id: 'other' })
    await settle(1_000)
    expect(own.became).toEqual([['#/chat/other', undefined]])
  })
})
