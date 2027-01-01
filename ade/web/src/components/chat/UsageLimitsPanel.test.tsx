// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import {
  resetUsageLimitsForTests,
  useUsageLimits,
} from '@/hooks/use-usage-limits'
import {
  NO_CHAT_CAPABILITIES,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { getIiiClient } from '@/lib/iii-client'
import { useSlashEntries } from '@/lib/slash-lists'
import { UsageLimitsPanel } from './UsageLimitsPanel'

vi.mock('@/lib/iii-client', () => ({ getIiiClient: vi.fn() }))

const HOUR = 3_600_000
const usage = (used: number, age = 0) => ({
  as_of_ms: Date.now() - age,
  windows: [
    { kind: 'five_hour', used_percent: used, resets_at_ms: Date.now() + HOUR },
  ],
})
const list = () => ({
  harnesses: [
    {
      id: 'codex',
      name: 'Codex',
      runs: ['acp-codex'],
      default: 'main',
      accounts: [
        { id: 'other', name: 'Other', usage: null },
        { id: 'main', name: 'Main', usage: usage(40, HOUR) },
      ],
    },
  ],
})
let fresh: () => Promise<unknown>
let listed: () => Promise<unknown>
const call = vi.fn(async (fn: string) =>
  fn === 'harness::accounts::list' ? listed() : fresh(),
)

/** The account events, as the page observes them. */
let changed: (() => void) | null
const offObserver = vi.fn(() => {
  changed = null
})
const offHandler = vi.fn()
const client = {
  call,
  browserId: 'tab',
  on: vi.fn((_fn: string, handler: () => void) => {
    handlers.push(handler)
    return offHandler
  }),
  observe: vi.fn((_source: string, _target: string) => {
    changed = handlers[handlers.length - 1]
    return offObserver
  }),
}
let handlers: (() => void)[]
const lists = () =>
  call.mock.calls.filter(([fn]) => fn === 'harness::accounts::list').length

let limits: ReturnType<typeof useUsageLimits>
let current: string | null
function Chat({ on }: { on: string }) {
  limits = useUsageLimits(on)
  if (!limits.shown) return null
  return (
    <UsageLimitsPanel
      limits={limits.shown}
      current={current}
      onClose={limits.close}
    />
  )
}
let host: HTMLElement
let root: Root
const show = (on: string) =>
  act(async () =>
    root.render(
      <TooltipProvider>
        <Chat on={on} />
      </TooltipProvider>,
    ),
  )

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  setChatCapabilitiesForTests({
    ...NO_CHAT_CAPABILITIES,
    loaded: true,
    accounts: true,
  })
  vi.mocked(getIiiClient).mockResolvedValue(client as never)
  handlers = []
  changed = null
  listed = async () => list()
  current = null
  fresh = async () => ({
    harnesses: [
      {
        id: 'codex',
        accounts: [
          { id: 'main', usage: usage(100) },
          { id: 'other', usage: null },
        ],
      },
    ],
  })
  host = document.createElement('div')
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  resetUsageLimitsForTests()
  setChatCapabilitiesForTests(null)
  vi.clearAllMocks()
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

const accounts = () =>
  [...host.querySelectorAll('[data-usage-account]')].map(
    (el) => el.textContent ?? '',
  )

describe('usage limits', () => {
  it('shows the last figures at once, with their age, and then new ones', async () => {
    let arrive = (_: unknown) => {}
    const read = fresh
    fresh = () =>
      new Promise((resolve) => {
        arrive = resolve
      })
    await show('acp-codex')
    expect(host.innerHTML).toBe('')
    await act(async () => limits.open?.())
    // The chat's own first; one nobody has read is not 0 %.
    expect(accounts()[0]).toMatch(/^This chat · Main.*40%.*Read an hour ago\.$/)
    expect(accounts()[1]).toMatch(/^Other.*Unknown/)
    expect(accounts()[1]).not.toContain('%')
    expect(host.textContent).toContain('reading…')
    await act(async () => arrive(await read()))
    expect(accounts()[0]).toContain('100%')
    expect(accounts()[0]).not.toContain('Read')
    expect(host.textContent).not.toContain('reading…')
    expect(call).toHaveBeenCalledWith(
      'harness::accounts::usage::read',
      { harness: 'codex', refresh: true },
      expect.anything(),
    )
    await act(async () => host.querySelector('button')?.click())
    expect(host.innerHTML).toBe('')
  })

  it('keeps the figures of before when a reading fails', async () => {
    fresh = async () => Promise.reject(new Error('timeout'))
    await show('acp-codex')
    await act(async () => limits.open?.())
    expect(host.textContent).toContain('40%')
    expect(host.textContent).toContain(
      'Couldn’t be read just now; these are from an hour ago.',
    )
    expect(host.textContent).not.toContain('reading…')
  })

  // Prevents: old figures that look new, because the harness answered without
  // these accounts.
  it.each([
    ['all accounts', []],
    [
      'one of them',
      [{ id: 'codex', accounts: [{ id: 'other', usage: null }] }],
    ],
  ])(
    'keeps the figures of before when the answer leaves out %s',
    async (_what, harnesses) => {
      fresh = async () => ({ harnesses })
      await show('acp-codex')
      await act(async () => limits.open?.())
      expect(host.textContent).toContain('40%')
      expect(host.textContent).toContain(
        'Couldn’t be read just now; these are from an hour ago.',
      )
    },
  )

  // Prevents: good figures of one account lost because another had none.
  it('takes the figures that came, and says that not all did', async () => {
    fresh = async () => ({
      harnesses: [
        { id: 'codex', accounts: [{ id: 'main', usage: usage(77) }] },
      ],
    })
    await show('acp-codex')
    await act(async () => limits.open?.())
    expect(accounts()[0]).toContain('77%')
    expect(accounts()[0]).not.toContain('Couldn’t be read')
    expect(accounts()[1]).toContain('Couldn’t be read just now')
  })

  // Prevents: known figures give way to "nobody has read its limits yet".
  it('keeps the figures of before when there are no new ones', async () => {
    fresh = async () => ({
      harnesses: [
        {
          id: 'codex',
          accounts: [
            { id: 'main', usage: null },
            { id: 'other', usage: null },
          ],
        },
      ],
    })
    await show('acp-codex')
    await act(async () => limits.open?.())
    expect(accounts()[0]).toMatch(/40%.*Read an hour ago\.$/)
  })

  // Prevents: the old default is "this chat" again, because figures that were
  // asked for earlier bring the old list back.
  it('puts figures onto the accounts as they are by then', async () => {
    let arrive = (_: unknown) => {}
    fresh = () => new Promise((resolve) => (arrive = resolve))
    await show('acp-codex')
    await act(async () => limits.open?.())
    const slow = arrive
    const later = list()
    later.harnesses[0].default = 'other'
    listed = async () => later
    fresh = async () => Promise.reject(new Error('timeout'))
    await act(async () => limits.open?.())
    expect(accounts()[0]).toMatch(/^This chat · Other/)
    await act(async () =>
      slow({
        harnesses: [
          {
            id: 'codex',
            accounts: [
              { id: 'main', usage: usage(77) },
              { id: 'other', usage: null },
            ],
          },
        ],
      }),
    )
    expect(accounts()[0]).toMatch(/^This chat · Other/)
    expect(accounts()[1]).toContain('77%')
  })

  // Prevents: figures of an account nobody is signed in to any more.
  it('leaves an account without figures that signed out meanwhile', async () => {
    let arrive = (_: unknown) => {}
    fresh = () => new Promise((resolve) => (arrive = resolve))
    await show('acp-codex')
    await act(async () => limits.open?.())
    const slow = arrive
    const later = list()
    Object.assign(later.harnesses[0].accounts[1], {
      state: 'signed_out',
      usage: null,
    })
    listed = async () => later
    fresh = async () => Promise.reject(new Error('timeout'))
    await act(async () => limits.open?.())
    await act(async () =>
      slow({
        harnesses: [
          { id: 'codex', accounts: [{ id: 'main', usage: usage(77) }] },
        ],
      }),
    )
    expect(host.textContent).toContain('Not signed in.')
    expect(host.textContent).not.toContain('77%')
  })

  it('has the account this chat runs on first', async () => {
    current = 'other'
    await show('acp-codex')
    await act(async () => limits.open?.())
    expect(accounts()[0]).toMatch(/^This chat · Other/)
    expect(host.textContent?.match(/This chat/g)).toHaveLength(1)
    // One that is gone stands for no other.
    current = 'gone'
    await show('acp-codex')
    expect(host.textContent).not.toContain('This chat')
  })

  it('reads the accounts again when it is opened', async () => {
    await show('acp-codex')
    const later = list()
    later.harnesses[0].accounts.push({ id: 'new', name: 'New', usage: null })
    listed = async () => later
    await act(async () => limits.open?.())
    expect(accounts()).toHaveLength(3)
  })

  it('asks again for a chat whose accounts were not there before', async () => {
    listed = async () => ({ harnesses: [] })
    await show('acp-codex')
    expect(limits.open).toBeNull()
    expect(limits.pending).toBe(false)
    listed = async () => list()
    await show('openai')
    await show('nothing')
    await act(async () => root.unmount())
    root = createRoot(host)
    await show('acp-codex')
    expect(limits.open).not.toBeNull()
  })

  // Prevents: the command missing until a reload, after its agent was away for a
  // moment or somebody signed in to the first account.
  it('asks again when a menu opens, while the chat has no accounts', async () => {
    let openMenu = () => {}
    function Menu() {
      openMenu = useSlashEntries({
        harness: undefined,
        compact: false,
        leads: true,
      }).refresh
      return null
    }
    const page = () =>
      act(async () =>
        root.render(
          <TooltipProvider>
            <Chat on="acp-codex" />
            <Menu />
          </TooltipProvider>,
        ),
      )
    listed = async () => ({ harnesses: [] })
    await page()
    expect(limits.open).toBeNull()
    await act(async () => openMenu())
    expect(limits.open).toBeNull()
    expect(client.observe).not.toHaveBeenCalled()
    listed = async () => list()
    await act(async () => openMenu())
    expect(limits.open).not.toBeNull()
    // Known now: a menu asks nobody any more.
    const before = lists()
    await act(async () => openMenu())
    expect(lists()).toBe(before)
  })

  // Prevents: an open panel that shows accounts as they were, and one that is
  // closed and still has tmux look every second.
  it('follows the accounts while it is open, and only then', async () => {
    await show('acp-codex')
    expect(client.observe).not.toHaveBeenCalled()
    await act(async () => limits.open?.())
    expect(client.observe).toHaveBeenCalledExactlyOnceWith(
      'harness::accounts::on-changed',
      expect.stringMatching(/^iii::console::accounts_changed::\w+::tab$/),
    )
    const later = list()
    later.harnesses[0].accounts.push({ id: 'new', name: 'New', usage: null })
    listed = async () => later
    await act(async () => changed?.())
    expect(accounts()).toHaveLength(3)
    // Opened again, it is the same panel.
    await act(async () => limits.open?.())
    expect(client.observe).toHaveBeenCalledOnce()
    await act(async () => limits.close())
    expect(offObserver).toHaveBeenCalledOnce()
  })

  // Prevents: the last change lost, because the list that was on its way is from
  // before it; and a reading for each of many.
  it('reads once more for changes that come during a reading', async () => {
    await show('acp-codex')
    await act(async () => limits.open?.())
    let arrive = (_: unknown) => {}
    listed = () => new Promise((resolve) => (arrive = resolve))
    const before = lists()
    await act(async () => changed?.())
    await act(async () => {
      changed?.()
      changed?.()
    })
    expect(lists()).toBe(before + 1)
    const later = list()
    later.harnesses[0].accounts.push({ id: 'new', name: 'New', usage: null })
    listed = async () => later
    await act(async () => arrive(list()))
    expect(lists()).toBe(before + 2)
    expect(accounts()).toHaveLength(3)
  })

  // Prevents: a panel that is gone from under the reader's eyes when the agent's
  // worker starts anew, and a worker that is gone for good still offered after it.
  it.each([
    ['the list leaves its family out', () => []],
    [
      'the list has it without accounts',
      () => [{ ...list().harnesses[0], accounts: [], state: 'install' }],
    ],
  ])(
    'stays open with its figures when %s, and is not offered after that',
    async (_what, harnesses) => {
      await show('acp-codex')
      await act(async () => limits.open?.())
      listed = async () => ({ harnesses: harnesses() })
      await act(async () => changed?.())
      expect(accounts()[0]).toContain('100%')
      expect(limits.open).toBeNull()
      // It is back.
      listed = async () => list()
      await act(async () => changed?.())
      expect(limits.open).not.toBeNull()
      expect(accounts()).toHaveLength(2)
      listed = async () => ({ harnesses: harnesses() })
      await act(async () => changed?.())
      await act(async () => limits.close())
      expect(host.innerHTML).toBe('')
      expect(limits.open).toBeNull()
    },
  )

  // Prevents: the figures of another account shown as this chat's while the worker
  // of its accounts starts anew and tmux answers in its place.
  it('keeps its accounts while tmux stands in for their worker', async () => {
    const own = list()
    Object.assign(own.harnesses[0], { owner: 'provider-openai-codex' })
    listed = async () => own
    await show('acp-codex')
    await act(async () => limits.open?.())
    const tmux = list()
    Object.assign(tmux.harnesses[0], {
      owner: 'tmux',
      default: 'default',
      accounts: [{ id: 'default', name: 'Default', usage: usage(3) }],
    })
    listed = async () => tmux
    await act(async () => changed?.())
    expect(accounts()).toHaveLength(2)
    expect(accounts()[0]).toMatch(/^This chat · Main.*100%/)
    own.harnesses[0].accounts.pop()
    listed = async () => own
    await act(async () => changed?.())
    expect(accounts()).toHaveLength(1)
  })

  // Prevents: old figures that look read just now, because tmux answered for an
  // account of its own.
  it('says so when it is opened while tmux stands in', async () => {
    const own = list()
    Object.assign(own.harnesses[0], { owner: 'provider-openai-codex' })
    listed = async () => own
    await show('acp-codex')
    const tmux = list()
    Object.assign(tmux.harnesses[0], {
      owner: 'tmux',
      accounts: [{ id: 'default', name: 'Default', usage: usage(3) }],
    })
    listed = async () => tmux
    await act(async () => limits.open?.())
    expect(accounts()).toHaveLength(2)
    expect(accounts()[0]).toContain('40%')
    expect(accounts()[0]).toContain('Couldn’t be read just now')
    expect(host.textContent).not.toContain('reading…')
  })

  // Prevents: "couldn't be read" beside figures that came after that.
  it('says no longer that a reading failed beside newer figures', async () => {
    vi.useFakeTimers({ now: new Date('2026-12-25T12:00:00Z') })
    fresh = async () => Promise.reject(new Error('timeout'))
    await show('acp-codex')
    await act(async () => limits.open?.())
    expect(accounts()[0]).toContain('Couldn’t be read just now')
    vi.setSystemTime(new Date('2026-12-25T12:00:05Z'))
    const later = list()
    later.harnesses[0].accounts[1].usage = usage(55)
    listed = async () => later
    await act(async () => changed?.())
    expect(accounts()[0]).toContain('55%')
    expect(accounts()[0]).not.toContain('Couldn’t be read')
    // Nobody has read this one since.
    expect(accounts()[1]).toContain('Couldn’t be read just now')
  })

  it('says so when its agent goes away while it is being opened', async () => {
    await show('acp-codex')
    listed = async () => ({ harnesses: [] })
    await act(async () => limits.open?.())
    expect(host.textContent).toContain('40%')
    expect(host.textContent).toContain('Couldn’t be read just now')
  })

  it('observes once for two panels, until the last one is closed', async () => {
    const both: ReturnType<typeof useUsageLimits>[] = []
    function Pane({ n }: { n: number }) {
      both[n] = useUsageLimits('acp-codex')
      return null
    }
    await act(async () =>
      root.render(
        <>
          <Pane n={0} />
          <Pane n={1} />
        </>,
      ),
    )
    await act(async () => both[0].open?.())
    await act(async () => both[1].open?.())
    expect(client.observe).toHaveBeenCalledOnce()
    await act(async () => both[0].close())
    expect(offObserver).not.toHaveBeenCalled()
    await act(async () => both[1].close())
    expect(offObserver).toHaveBeenCalledOnce()
    expect(offHandler).toHaveBeenCalledOnce()
  })

  it('observes nothing when it is closed before the engine is there', async () => {
    await show('acp-codex')
    let arrive = (_: never) => {}
    vi.mocked(getIiiClient).mockReturnValue(
      new Promise((resolve) => (arrive = resolve as never)),
    )
    await act(async () => limits.open?.())
    await act(async () => limits.close())
    await act(async () => arrive(client as never))
    expect(client.observe).not.toHaveBeenCalled()
  })

  it('asks again when another model is picked that has no accounts either', async () => {
    listed = async () => ({ harnesses: [] })
    await show('openai')
    expect(limits.open).toBeNull()
    listed = async () => list()
    await show('acp-codex')
    expect(limits.open).not.toBeNull()
  })

  it('says so until the list has come, and asks again after one that did not', async () => {
    vi.useFakeTimers()
    listed = async () => Promise.reject(new Error('timeout'))
    await show('acp-codex')
    expect(limits.pending).toBe(true)
    await act(async () => vi.advanceTimersByTimeAsync(20_000))
    const before = lists()
    // The next one waits twice as long.
    await act(async () => vi.advanceTimersByTimeAsync(39_000))
    expect(lists()).toBe(before)
    listed = async () => list()
    await act(async () => vi.advanceTimersByTimeAsync(1_000))
    expect(limits.pending).toBe(false)
    expect(limits.open).not.toBeNull()
  })

  it('is still being read while the second of two readings is on its way', async () => {
    const arrive: (() => void)[] = []
    const read = fresh
    fresh = () =>
      new Promise((resolve) => {
        arrive.push(() => void read().then(resolve))
      })
    await show('acp-codex')
    await act(async () => limits.open?.())
    await act(async () => limits.open?.())
    await act(async () => arrive[0]())
    expect(host.textContent).toContain('reading…')
    await act(async () => arrive[1]())
    expect(host.textContent).not.toContain('reading…')
  })

  it('moves its words on while it stays open, and reads nothing for that', async () => {
    vi.useFakeTimers({ now: new Date('2026-12-25T12:00:00Z') })
    await show('acp-codex')
    await act(async () => limits.open?.())
    const calls = call.mock.calls.length
    expect(accounts()[0]).toContain('Resets')
    await act(async () => vi.advanceTimersByTimeAsync(HOUR + 60_000))
    expect(accounts()[0]).toContain('Reset since the last reading')
    expect(accounts()[0]).toContain('Read an hour ago.')
    expect(call).toHaveBeenCalledTimes(calls)
  })

  it('is not offered for a chat nobody knows the limits of', async () => {
    await show('openai')
    expect(limits.open).toBeNull()
    await show('acp-codex')
    await act(async () => limits.open?.())
    expect(host.textContent).toContain('Codex')
    // Another model or harness: those limits are not this chat's.
    await show('openai')
    expect(host.innerHTML).toBe('')
    // Back again, it doesn't open by itself.
    await show('acp-codex')
    expect(host.innerHTML).toBe('')
  })

  it('asks nothing of an engine without it', async () => {
    setChatCapabilitiesForTests({ ...NO_CHAT_CAPABILITIES, loaded: true })
    await show('acp-codex')
    expect(call).not.toHaveBeenCalled()
    expect(limits.open).toBeNull()
  })
})
