// @vitest-environment jsdom
import { act, Profiler } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ToastProvider } from '@/components/ui/Toast'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import type { ChatWindows } from '@/lib/chat-windows'
import { ringForCompletionEvent } from '@/lib/completion-bell'
import type { Notice } from '@/lib/notices/harness'
import { noticeDeviceId, updateNoticeSettings } from '@/lib/notices/settings'
import { setWay } from '@/lib/notices/ways'
import { NoticesHost } from './NoticesHost'
import { DONE_TOAST_MS, LONG_TOAST_MS } from './NoticeToasts'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  /** The notices' first, then the harness's start. */
  handlers: [] as ((event: unknown) => void)[],
  observed: [] as string[],
  openConversation: vi.fn(),
  getSession: vi.fn(),
  once: vi.fn(async (_key: string, _act: () => Promise<boolean>) => true),
}))
vi.mock('@/lib/backend', () => ({ getDefaultBackend: () => ({ id: 'real' }) }))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: mocks.call,
    on: (_id: string, handler: (event: unknown) => void) => {
      mocks.handlers.push(handler)
      return () => {
        mocks.handlers = mocks.handlers.filter((other) => other !== handler)
      }
    },
    observe: (source: string | { function_id: string }) => {
      mocks.observed.push(
        typeof source === 'string' ? source : source.function_id,
      )
      return () => {}
    },
    addConnectionStateListener: (listener: (state: string) => void) => {
      listener('connected')
      return () => {}
    },
  }),
}))
vi.mock('@/lib/conversations-context', () => ({
  useConversationsCtx: () => ({
    conversations: [{ id: 'chat-a', title: 'Groceries' }],
    conversationRecords: [{ id: 'chat-a', title: 'Groceries' }],
    openConversation: mocks.openConversation,
  }),
}))
vi.mock('@/lib/sessions/api', () => ({ getSession: mocks.getSession }))
vi.mock('@/lib/once-per-browser', () => ({ oncePerBrowser: mocks.once }))

const place = vi.fn(() => 'here')
const windows = {
  own: null as string | null,
  place,
  open: vi.fn(),
}
const uncover = vi.fn()
let commits = 0
let root: Root
let host: HTMLElement

async function mount({ covered = false } = {}) {
  await act(async () => {
    root.render(
      <Profiler
        id="notices"
        onRender={() => {
          commits += 1
        }}
      >
        <ToastProvider>
          <NoticesHost
            windows={windows as unknown as ChatWindows}
            covered={covered}
            uncover={uncover}
          />
        </ToastProvider>
      </Profiler>,
    )
  })
  await pass(300)
}

const pass = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })

/** Somebody is here. */
const used = () =>
  act(async () => {
    window.dispatchEvent(new Event('pointerdown'))
  })

let revision = 0
const notice = (patch: Partial<Notice> = {}): Notice => {
  revision += 1_000
  return {
    id: 'n-a',
    session_id: 'chat-a',
    kind: 'needs-you',
    revision,
    news: patch.revision ?? revision,
    ...patch,
  }
}
const send = (op: 'show' | 'take-back', sent: Notice) =>
  mocks.handlers[0]({ op, notice: sent, ring: noticeDeviceId() })
const show = (sent: Notice) =>
  act(async () => {
    send('show', sent)
    await vi.advanceTimersByTimeAsync(50)
  })
const shownCalls = () =>
  mocks.call.mock.calls.filter(([id]) => id === 'harness::notices::shown')
const region = () =>
  document.querySelector('[role="region"][aria-label="Notifications"]')
/** Those that lie in front: the others show no words. */
const readable = () =>
  [...document.querySelectorAll('[data-toast-content]:not([data-behind])')].map(
    ({ textContent }) => textContent,
  )
const confirmed = () =>
  shownCalls().map(([, { id, revision }]) => `${id}:${revision}`)
const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (candidate) =>
      candidate.textContent === label ||
      candidate.getAttribute('aria-label') === label,
  )
const click = (label: string) =>
  act(async () => {
    button(label)?.click()
    await vi.advanceTimersByTimeAsync(50)
  })

beforeEach(() => {
  vi.useFakeTimers({
    toFake: ['setTimeout', 'clearTimeout', 'Date', 'setInterval'],
  })
  localStorage.clear()
  sessionStorage.clear()
  vi.clearAllMocks()
  mocks.observed = []
  mocks.handlers = []
  mocks.call.mockResolvedValue({ ok: true, open: [] })
  mocks.once.mockResolvedValue(true)
  place.mockReturnValue('here')
  windows.own = null
  commits = 0
  vi.spyOn(document, 'hasFocus').mockReturnValue(true)
  setChatCapabilitiesForTests({ notices: true })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
  updateNoticeSettings({ mode: 'sound', onlyNeedsYou: false, showNames: false })
  vi.useRealTimers()
  vi.restoreAllMocks()
})

const bell = () =>
  ringForCompletionEvent(
    {
      session_id: 'chat-a',
      status: 'done',
      previous_status: 'working',
      timestamp: 1,
    } as never,
    { hierarchyResolved: true, status: 'working' },
  )

describe('NoticesHost', () => {
  it('an engine without notices: nothing is asked, drawn or heard, the bell rings', async () => {
    setChatCapabilitiesForTests({ notices: false })
    await mount()
    await pass(120_000)
    expect(mocks.call).not.toHaveBeenCalled()
    expect(mocks.observed).toEqual([])
    expect(region()?.textContent ?? '').toBe('')
    expect(await bell()).toBe(true)
  })

  it('N28: with notices the harness says who rings, until they are gone', async () => {
    await mount()
    expect(mocks.observed).toEqual([
      'harness::notices::on-changed',
      'harness::on-ready',
    ])
    expect(await bell()).toBe(false)
    await act(async () => setChatCapabilitiesForTests({ notices: false }))
    expect(await bell()).toBe(true)
  })

  it('N28: a harness that does not answer leaves the bell alone', async () => {
    mocks.call.mockRejectedValue({ code: 'function_not_found' })
    await mount()
    expect(await bell()).toBe(true)
  })

  it('N21: the toast says what it wants and in which chat, and confirms itself', async () => {
    await mount()
    const asked = notice({ asks: 'approval' })
    await show(asked)
    expect(readable()).toEqual(['Approval neededGroceriesOpen chat'])
    expect(shownCalls()).toEqual([
      [
        'harness::notices::shown',
        { device_id: noticeDeviceId(), id: 'n-a', revision: asked.revision },
        expect.anything(),
      ],
    ])
  })

  it('N21: the approval is given and a question still waits: other words, no second notice', async () => {
    await mount()
    const asked = notice({ asks: 'approval' })
    await show(asked)
    await act(async () =>
      mocks.handlers[0]({
        op: 'show',
        notice: { ...asked, asks: 'input', revision: asked.revision + 1 },
      }),
    )
    expect(readable()).toEqual(['Input neededGroceriesOpen chat'])
  })

  it('N22: the name switch is for the system alone', async () => {
    updateNoticeSettings({ showNames: false })
    await mount()
    await show(notice())
    expect(region()?.textContent).toContain('Groceries')
  })

  it('N17: taken back before it was drawn: never on screen, never confirmed', async () => {
    await mount()
    await act(async () => {
      const asked = notice()
      send('show', asked)
      send('take-back', asked)
      await vi.advanceTimersByTimeAsync(50)
    })
    expect(region()?.textContent ?? '').not.toContain('A chat needs you')
    expect(shownCalls()).toEqual([])
  })

  it('N16: the next one of a chat takes its place, and is confirmed too', async () => {
    await mount()
    await show(notice())
    await show(notice({ kind: 'failed' }))
    expect(region()?.textContent).toContain('Chat failed')
    expect(region()?.textContent).not.toContain('A chat needs you')
    expect(shownCalls()).toHaveLength(2)
  })

  it('N16: the newer one of a chat comes in front of the others', async () => {
    await mount()
    await show(notice({ kind: 'failed' }))
    await show(notice({ id: 'n-b', session_id: 'chat-b' }))
    const asked = notice()
    await show(asked)
    expect(readable()).toEqual(['A chat needs youGroceriesOpen chat'])
    expect(confirmed().at(-1)).toBe(`n-a:${asked.revision}`)
  })

  it('N16: one that comes while its old toast is closing is there', async () => {
    await mount()
    const asked = notice()
    await show(asked)
    const next = notice({ kind: 'failed' })
    await act(async () => {
      send('take-back', { ...asked, revision: asked.revision + 1 })
      await vi.advanceTimersByTimeAsync(0)
      send('show', next)
      await vi.advanceTimersByTimeAsync(50)
    })
    await pass(1_000)
    expect(readable()).toEqual(['Chat failedGroceriesOpen chat'])
    expect(confirmed()).toContain(`n-a:${next.revision}`)
  })

  it('N32: one behind another is confirmed once the stack is opened', async () => {
    await mount()
    const covered = notice()
    const front = notice({ id: 'n-b', session_id: 'chat-b' })
    await act(async () => {
      send('show', covered)
      send('show', front)
      await vi.advanceTimersByTimeAsync(50)
    })
    expect(confirmed()).toEqual([`n-b:${front.revision}`])
    await act(async () => {
      region()?.dispatchEvent(new MouseEvent('mouseover', { bubbles: true }))
    })
    expect(confirmed()).toContain(`n-a:${covered.revision}`)
  })

  it('N32: covered while the person was away, it is not confirmed when they are back', async () => {
    await mount()
    const focus = vi.mocked(document.hasFocus)
    // It can't be heard here either, or the sound would confirm it.
    mocks.once.mockResolvedValue(false)
    focus.mockReturnValue(false)
    const look = () =>
      act(async () => {
        document.dispatchEvent(new Event('visibilitychange'))
      })
    await look()
    const covered = notice()
    const front = notice({ id: 'n-b', session_id: 'chat-b' })
    await show(covered)
    await show(front)
    const before = confirmed()
    focus.mockReturnValue(true)
    await look()
    expect(before).toEqual([])
    expect(confirmed()).toEqual([`n-b:${front.revision}`])
  })

  it('N15: a bundle that shrinks stays where it is', async () => {
    await mount()
    const three = notice({ kind: 'done', chats: ['a', 'b', 'c'] })
    await show(three)
    await show(notice({ id: 'n-b', session_id: 'chat-b' }))
    await act(async () => {
      const chats = ['a', 'b']
      mocks.handlers[0]({
        op: 'show',
        notice: { ...three, revision: three.revision + 1, chats },
      })
    })
    expect(region()?.textContent).toContain('2 chats completed')
    expect(readable()).toEqual(['A chat needs youOpen chat'])
  })

  it('N36: "done" goes soon, what needs the person a little later', async () => {
    await mount()
    await used()
    await show(notice())
    await show(notice({ id: 'n-b', session_id: 'chat-b', kind: 'done' }))
    expect(region()?.textContent).toContain('Chat completed')
    mocks.call.mockResolvedValue({
      open: [{ ...notice(), revision: revision - 2_000 }],
    })
    await pass(DONE_TOAST_MS + 1_000)
    expect(region()?.textContent).not.toContain('Chat completed')
    expect(region()?.textContent).toContain('A chat needs you')
    await pass(LONG_TOAST_MS)
    expect(region()?.textContent ?? '').not.toContain('A chat needs you')
  })

  it.each(['needs-you', 'failed', 'limit'] as const)(
    '%s: waits for somebody, and has its whole time once they are back',
    async (kind) => {
      await mount()
      const told = notice({ kind })
      // The harness goes on naming it: nobody has settled it.
      mocks.call.mockResolvedValue({ ok: true, open: [told] })
      await show(told)
      await pass(LONG_TOAST_MS * 3 + 700)
      expect(readable()).toHaveLength(1)
      await used()
      await pass(LONG_TOAST_MS - 1_000)
      expect(readable()).toHaveLength(1)
      await pass(2_500)
      expect(readable()).toEqual([])
    },
  )

  it('gone by its time it stays gone, until there is news of that chat', async () => {
    await mount()
    await used()
    const asked = notice()
    mocks.call.mockResolvedValue({ ok: true, open: [asked] })
    await show(asked)
    await pass(LONG_TOAST_MS + 1_500)
    expect(readable()).toEqual([])
    await show(asked)
    expect(readable()).toEqual([])
    await show(notice({ kind: 'failed' }))
    expect(readable()).toEqual(['Chat failedGroceriesOpen chat'])
  })

  it('N15: four chats are one line, with nothing to open', async () => {
    await mount()
    await show(notice({ kind: 'done', chats: ['a', 'b', 'c', 'd'] }))
    expect(region()?.textContent).toContain('4 chats completed')
    expect(button('Open chat')).toBeUndefined()
  })

  it('N18: "ok: false" is no answer: the bell stays until there is one', async () => {
    mocks.call.mockResolvedValue({ ok: false, open: [notice()] })
    await mount()
    expect(await bell()).toBe(true)
    expect(region()?.textContent ?? '').not.toContain('A chat needs you')
    mocks.call.mockResolvedValue({ ok: true, open: [] })
    await pass(3_000)
    expect(await bell()).toBe(false)
  })

  it('a beat every half minute draws nothing', async () => {
    await mount()
    const before = commits
    const asked = mocks.call.mock.calls.length
    for (let i = 0; i < 10; i += 1) {
      window.dispatchEvent(new Event('pointerdown'))
      await pass(30_000)
    }
    expect(mocks.call.mock.calls.length).toBeGreaterThan(asked + 5)
    expect(commits).toBe(before)
  })
})

describe('N24: a click', () => {
  it('opens the chat and closes the toast', async () => {
    await mount()
    await show(notice())
    await click('Open chat')
    expect(mocks.openConversation).toHaveBeenCalledWith('chat-a')
    await pass(1_000)
    expect(region()?.textContent ?? '').not.toContain('A chat needs you')
  })

  it('brings the window of a chat that is in its own', async () => {
    place.mockReturnValue('away')
    await mount()
    await show(notice())
    await click('Open chat')
    expect(windows.open).toHaveBeenCalledWith('chat-a')
    expect(mocks.openConversation).not.toHaveBeenCalled()
  })

  it('with the settings open, closes them first', async () => {
    await mount({ covered: true })
    await show(notice())
    await click('Open chat')
    expect(uncover).toHaveBeenCalled()
    expect(mocks.openConversation).toHaveBeenCalledWith('chat-a')
  })

  it('on a chat that is gone says so', async () => {
    mocks.getSession.mockResolvedValue(null)
    await mount()
    await show(notice({ session_id: 'chat-z' }))
    await click('Open chat')
    expect(mocks.openConversation).not.toHaveBeenCalled()
    expect(region()?.textContent).toContain('This chat is gone')
  })

  it('on a chat this list has not loaded opens it', async () => {
    mocks.getSession.mockResolvedValue({ session_id: 'chat-z' })
    await mount()
    await show(notice({ session_id: 'chat-z' }))
    await click('Open chat')
    expect(mocks.openConversation).toHaveBeenCalledWith('chat-z')
  })

  it('on the cross closes it, and tells nobody to open anything', async () => {
    await mount()
    await show(notice())
    await click('Dismiss notification')
    await pass(1_000)
    expect(region()?.textContent ?? '').not.toContain('A chat needs you')
    expect(mocks.openConversation).not.toHaveBeenCalled()
  })
})

describe('what agents and programs send', () => {
  const sent = {
    id: 'x',
    title: 'The build failed',
    session_id: 'chat-a',
    by_agent: true,
    urgency: 'normal',
    revision: 5,
    news: 5,
  }
  const answers = (notifications: unknown[]) =>
    mocks.call.mockImplementation(async (id: string) =>
      id.startsWith('notifications::')
        ? { notifications }
        : { ok: true, open: [] },
    )
  const closed = () =>
    mocks.call.mock.calls.filter(([id]) => id === 'notifications::close')

  it('shows with the worker alone, and the bell still rings', async () => {
    setChatCapabilitiesForTests({ notices: false, notifications: true })
    answers([sent])
    await mount()
    expect(readable()[0]).toContain('The build failed')
    expect(readable()[0]).toContain('From the chat “Groceries”')
    mocks.once.mockClear()
    await bell()
    expect(mocks.once).toHaveBeenCalledTimes(1)
  })

  it('goes everywhere once it was up while somebody was here, not before', async () => {
    setChatCapabilitiesForTests({ notices: true, notifications: true })
    answers([sent])
    await mount()
    await pass(LONG_TOAST_MS * 3)
    // Nobody has touched anything: its words wait.
    expect(readable()).toHaveLength(1)
    expect(closed()).toEqual([])
    await used()
    await pass(LONG_TOAST_MS + 1_500)
    expect(closed()).toEqual([
      ['notifications::close', { id: 'x' }, { timeoutMs: 4_000 }],
    ])
  })

  it('stays until it is closed where it is urgent', async () => {
    setChatCapabilitiesForTests({ notices: true, notifications: true })
    answers([{ ...sent, urgency: 'urgent' }])
    await mount()
    await used()
    await pass(LONG_TOAST_MS * 3)
    expect(readable()).toHaveLength(1)
    expect(closed()).toEqual([])
  })

  it('comes when the worker does, without starting the harness’s anew', async () => {
    answers([sent])
    await mount()
    expect(readable()).toEqual([])
    const observed = mocks.observed.length
    await act(async () =>
      setChatCapabilitiesForTests({ notices: true, notifications: true }),
    )
    await pass(300)
    expect(readable()[0]).toContain('The build failed')
    expect(mocks.observed.slice(observed).sort()).toEqual([
      'notifications::on-changed',
      'notifications::on-settings-changed',
    ])
  })
})

describe('a way to reach me away from every console', () => {
  const on = {
    worker: 'ntfy',
    function_id: 'ntfy::tell',
    namespace: 'local',
    name: 'ntfy',
    titles: false,
    fixed_words: false,
    since_ms: 42,
  }
  const open = async () => {
    setChatCapabilitiesForTests({ notificationWays: true })
    await mount()
    expect(mocks.observed).toEqual(['notifications::on-ways-changed'])
  }
  const hear = (event: unknown) => act(async () => mocks.handlers[0](event))
  const writes = () =>
    mocks.call.mock.calls.filter(([id]) => id === 'notifications::ways::set')

  it('offers Undo on another console and switches the way off', async () => {
    await open()
    await hear({ now: on })
    expect(readable()[0]).toContain('Your notices now go to “ntfy” too')
    expect(readable()[0]).toContain('Changed in the app or by a program.')
    mocks.call
      .mockResolvedValueOnce({ offered: [on], on })
      .mockResolvedValue({ offered: [on] })
    await click('Undo')
    expect(writes()).toEqual([['notifications::ways::set', { on: false }]])
    await pass(300)
    expect(readable()).toEqual([])
  })

  it('never undoes a later activation, even after a missed event', async () => {
    await open()
    await hear({ now: on })
    mocks.call.mockResolvedValue({ offered: [on], on: { ...on, since_ms: 43 } })
    await click('Undo')
    expect(writes()).toEqual([])
  })

  it('says what happened when Undo failed', async () => {
    await open()
    await hear({ now: on })
    mocks.call
      .mockResolvedValueOnce({ offered: [on], on })
      .mockRejectedValueOnce(new Error())
    await click('Undo')
    expect(readable()[0]).toContain(
      'This was not saved. Try again in a moment.',
    )
  })

  it('replaces Undo with the reason it went off and leaves when the capability goes', async () => {
    await open()
    await hear({ now: on })
    await hear({ before: on, why: 'other-worker' })
    await pass(300)
    expect(readable()[0]).toContain(
      '“ntfy” is off: another worker answers under its function',
    )
    expect(readable()[0]).toContain('Changed in the app or by a program.')
    expect(button('Undo')).toBeUndefined()
    await act(async () =>
      setChatCapabilitiesForTests({ notificationWays: false }),
    )
    await pass(300)
    expect(mocks.handlers).toEqual([])
    expect(readable()).toEqual([])
  })

  it('does not announce title changes, ordinary switch-off or malformed events', async () => {
    await open()
    await hear({ now: { ...on, titles: true }, before: on })
    await hear({ before: on })
    await hear({ now: { name: 'ntfy' } })
    expect(readable()).toEqual([])
  })

  it('knows its own change both before and after the switch answers', async () => {
    await open()
    const local = { ...on, since_ms: 90 }
    mocks.call.mockImplementationOnce(async () => {
      mocks.handlers[0]({ now: local })
      return { offered: [on], on: local }
    })
    await act(async () => {
      await setWay(on)
    })
    await hear({ now: local })
    expect(readable()).toEqual([])
    await hear({ now: { ...on, since_ms: 91 } })
    expect(readable()[0]).toContain('Your notices now go to “ntfy” too')
  })
})
