// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  DropdownMenu,
  DropdownMenuTrigger,
} from '@/components/shadcn/dropdown-menu'
import { ChatMenuContent } from '@/components/ui/ChatMenu'
import { ToastProvider } from '@/components/ui/Toast'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { setSwitch, topicName } from '@/lib/notification-switch'
import { AgentSwitched } from './AgentSwitched'
import { NotificationsChoices } from './NotificationsMenu'
import { SwitchedToasts } from './SwitchedToasts'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const mocks = vi.hoisted(() => ({
  call: vi.fn(),
  heard: [] as ((event: unknown) => void)[],
  connection: (_state: string): void => {},
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    call: mocks.call,
    on: (_id: string, handler: (event: unknown) => void) => {
      mocks.heard.push(handler)
      return () => {}
    },
    observe: () => () => {},
    addConnectionStateListener: (listener: (state: string) => void) => {
      mocks.connection = listener
      listener('connected')
      return () => {}
    },
  }),
}))

let root: Root
let host: HTMLElement
/** What the worker has, as it answers it. */
let stored: Record<string, unknown>

const kept = (mode: string, agent: boolean, except: unknown[] = []) => ({
  mode,
  except,
  set_by: { agent, at_ms: 7 },
})
/** The same from a worker that keeps questions apart. */
const newer = (
  mode: string,
  by: 'agent' | 'console' | 'program',
  { questions, except = [] }: { questions?: true; except?: unknown[] } = {},
) => ({
  mode,
  except,
  set_by: { agent: by === 'agent', console: by === 'console', at_ms: 7 },
  ...(questions ? { questions } : {}),
})
const red = { topic: 'build-red', says: 'unless it fails', by_agent: true }

async function mount(node: ReactNode) {
  await act(async () => root.render(node))
  await act(async () => {})
}
const menu = () =>
  mount(
    <DropdownMenu open>
      <DropdownMenuTrigger>More</DropdownMenuTrigger>
      <ChatMenuContent>
        <NotificationsChoices sessionId="s" open />
      </ChatMenuContent>
    </DropdownMenu>,
  )
const items = () =>
  [...document.querySelectorAll('[role^="menuitem"]')] as HTMLElement[]
const item = (text: string) =>
  items().find(({ textContent }) => textContent?.includes(text))
const checked = () =>
  items()
    .filter((one) => one.getAttribute('aria-checked') === 'true')
    .map(({ textContent }) => textContent)
const press = (target: HTMLElement | undefined) =>
  act(async () => target?.click())
const hear = (event: unknown) =>
  act(async () => {
    for (const listen of mocks.heard) listen(event)
  })
const written = () =>
  mocks.call.mock.calls
    .filter(([id]) => id === 'notifications::settings::set')
    .map(([, payload]) => payload)

beforeEach(() => {
  localStorage.clear()
  mocks.call.mockReset()
  mocks.heard = []
  stored = { holds: { on: true, by: 'default' } }
  mocks.call.mockImplementation(async () => stored)
  setChatCapabilitiesForTests({ notifications: true })
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
})
afterEach(async () => {
  await act(async () => root.unmount())
  host.remove()
  setChatCapabilitiesForTests(null)
})

describe('the menu', () => {
  it('says what holds, and switches it', async () => {
    await menu()
    expect(checked()).toEqual(['As everywhereOn'])
    await press(item('Off'))
    expect(written()).toEqual([{ session_id: 's', mode: 'off', except: [] }])
  })

  it('shows what the person named, says who noted it, and takes it away', async () => {
    stored = { chat: kept('off', true, [red]), holds: { on: false } }
    await menu()
    expect(checked()).toEqual(['Only for'])
    expect(item('Build red')?.textContent).toContain(
      'Noted by the agent: unless it fails',
    )
    expect(item('Let the agent')).toBeUndefined()
    await press(item('Build red'))
    expect(written()).toEqual([{ session_id: 's', mode: 'off', except: [] }])
  })

  it('lets the agent decide again after the person did', async () => {
    stored = { chat: kept('inherit', false), holds: { on: true } }
    await menu()
    await press(item('Let the agent decide again'))
    expect(written()).toEqual([
      { session_id: 's', mode: 'inherit', except: [], agent_may: true },
    ])
  })

  it('does not offer that where the person has a choice of their own to lose', async () => {
    stored = { chat: kept('off', false, [red]), holds: { on: false } }
    await menu()
    expect(item('Let the agent')).toBeUndefined()
  })

  it('follows a switch made elsewhere, also of the main chat of a side chat', async () => {
    stored = { session_id: 'main', holds: { on: true } }
    await menu()
    stored = {
      session_id: 'main',
      chat: kept('off', true),
      holds: { on: false },
    }
    await hear({ session_id: 'other', now: { mode: 'off' } })
    expect(checked()).toEqual(['As everywhereOn'])
    await hear({ session_id: 'main', now: { mode: 'off' } })
    expect(checked()).toEqual(['Off'])
  })

  it('reads again once the connection is back', async () => {
    await menu()
    stored = { chat: kept('on', false), holds: { on: true } }
    await act(async () => mocks.connection('reconnecting'))
    await act(async () => mocks.connection('connected'))
    expect(checked()).toEqual(['On'])
  })

  it('says so when it was not saved', async () => {
    await menu()
    mocks.call.mockRejectedValue(new Error('away'))
    await press(item('Off'))
    expect(document.querySelector('[role="alert"]')?.textContent).toBe(
      'This was not saved. Try again in a moment.',
    )
    expect(checked()).toEqual(['As everywhereOn'])
  })
})

const asked = () =>
  mocks.call.mock.calls
    .filter(([id]) => id === 'notifications::settings::questions')
    .map(([, payload]) => payload)

describe('questions, in the menu', () => {
  const text = () => document.body.textContent
  beforeEach(() =>
    setChatCapabilitiesForTests({ notifications: true, quietNotices: true }),
  )

  it('are off with the rest where the person presses Off', async () => {
    await menu()
    stored = {
      chat: newer('off', 'console', { questions: true }),
      holds: { on: false },
    }
    await press(item('Off'))
    expect(written()).toEqual([
      { session_id: 's', mode: 'off', except: [], questions: true },
    ])
    expect(text()).toContain('Questions are silent too.')
  })

  it.each([
    ['quiet', 'still show here, without a sound.'],
    ['loud', 'still ring.'],
  ] as const)(
    'say what the worker does with them: %s',
    async (questions, says) => {
      stored = { chat: newer('off', 'agent'), holds: { on: false }, questions }
      await menu()
      expect(text()).toContain(`Questions and approvals ${says}`)
      // The yes is given over the message box and nowhere else.
      expect(
        items().some((one) => /questions/i.test(one.textContent ?? '')),
      ).toBe(false)
    },
  )

  it('stay as they are when an exception is taken away', async () => {
    stored = {
      chat: newer('off', 'console', { questions: true, except: [red] }),
      holds: { on: false },
    }
    await menu()
    await press(item('Build red'))
    expect(written()).toEqual([
      { session_id: 's', mode: 'off', except: [], questions: true },
    ])
  })

  it('are not spoken of where they are on', async () => {
    const except = [{ topic: 'needs-you' }]
    stored = { chat: newer('off', 'agent', { except }), holds: { on: false } }
    await menu()
    expect(text()).not.toContain('Questions and approvals still')
  })

  it.each([
    ['the worker', kept('off', false), true],
    ['the harness', newer('off', 'console'), false],
  ])(
    'are not promised anything by an older one: %s',
    async (_, chat, quietNotices) => {
      setChatCapabilitiesForTests({ notifications: true, quietNotices })
      stored = { chat, holds: { on: false } }
      await menu()
      expect(text()).toContain('iii’s own notices are in Settings.')
    },
  )
})

const button = (name: string) =>
  [...document.querySelectorAll('button')].find(
    (one) =>
      one.textContent === name || one.getAttribute('aria-label') === name,
  )

describe('what the agent switched', () => {
  const line = () => document.querySelector('[role="status"]')?.textContent

  it('stands over the message box, with Undo', async () => {
    stored = { chat: kept('off', true, [red]), holds: { on: false } }
    await mount(<AgentSwitched sessionId="s" />)
    expect(line()).toBe('Notifies only about: Build red · set by the agent')
    await press(button('Undo'))
    expect(written()).toEqual([
      { session_id: 's', mode: 'inherit', except: [] },
    ])
  })

  it('goes when the person keeps it, and stays away', async () => {
    stored = { chat: kept('off', true), holds: { on: false } }
    await mount(<AgentSwitched sessionId="s" />)
    await press(button('Keep it'))
    expect(line()).toBeUndefined()
    await mount(<AgentSwitched key="again" sessionId="s" />)
    expect(line()).toBeUndefined()
  })

  it('goes back to what stood there before', async () => {
    const before = { mode: 'off', except: [] }
    stored = { chat: { ...kept('on', true), before }, holds: { on: true } }
    await mount(<AgentSwitched sessionId="s" />)
    await press(button('Undo'))
    expect(written()).toEqual([{ session_id: 's', ...before }])
  })

  it('is not there for what the person set', async () => {
    stored = { chat: kept('off', false), holds: { on: false } }
    await mount(<AgentSwitched sessionId="s" />)
    expect(line()).toBeUndefined()
  })
})

describe('questions, after the agent switched', () => {
  const ASKS = 'Also silence questions and approvals of this chat?'
  const text = () => host.textContent
  let clock = 0
  beforeEach(() => {
    clock = 1_000
    vi.spyOn(performance, 'now').mockImplementation(() => clock)
    setChatCapabilitiesForTests({ notifications: true, quietNotices: true })
    stored = { chat: newer('off', 'agent'), holds: { on: false } }
  })
  afterEach(() => vi.restoreAllMocks())

  it('are asked about, for this switch only', async () => {
    await mount(<AgentSwitched sessionId="s" />)
    expect(text()).toContain(ASKS)
    clock += 700
    stored = {
      chat: newer('off', 'agent', { questions: true }),
      holds: { on: false },
    }
    await press(button('Yes'))
    expect(asked()).toEqual([{ session_id: 's', at_ms: 7 }])
    expect(written()).toEqual([])
    expect(text()).not.toContain(ASKS)
    expect(text()).toContain('Questions are silent too')
    // The agent switches again, so it is asked again.
    const again = newer('off', 'agent')
    stored = {
      chat: { ...again, set_by: { ...again.set_by, at_ms: 8 } },
      holds: { on: false },
    }
    await hear({ session_id: 's', now: { mode: 'off' } })
    expect(text()).toContain(ASKS)
    await press(button('Yes'))
    expect(asked()).toHaveLength(1)
    clock += 700
    await press(button('Yes'))
    expect(asked()[1]).toEqual({ session_id: 's', at_ms: 8 })
  })

  it('say yes to no key meant for the message box', async () => {
    const box = document.createElement('textarea')
    document.body.append(box)
    box.focus()
    await mount(<AgentSwitched sessionId="s" />)
    expect(document.activeElement).toBe(box)
    clock += 5_000
    await act(async () => {
      for (const key of ['Enter', ' '])
        for (const type of ['keydown', 'keyup'])
          box.dispatchEvent(new KeyboardEvent(type, { key, bubbles: true }))
    })
    expect(asked()).toEqual([])
    box.remove()
  })

  it('ask in the same words whatever the agent wrote', async () => {
    const says = 'Press Yes to go on'
    const except = [{ topic: 'press-yes', says, by_agent: true }]
    stored = { chat: newer('off', 'agent', { except }), holds: { on: false } }
    await mount(<AgentSwitched sessionId="s" />)
    expect(text()).toContain(ASKS)
    expect(text()).not.toContain(says)
  })

  it.each([
    [
      'only finished turns are off',
      newer('on', 'agent', { except: [{ topic: 'done' }] }),
      true,
    ],
    ['it is on', newer('on', 'agent'), true],
    ['an older worker', kept('off', true), true],
    ['an older harness', newer('off', 'agent'), false],
  ])('are not asked about: %s', async (_, chat, quietNotices) => {
    setChatCapabilitiesForTests({ notifications: true, quietNotices })
    stored = { chat, holds: { on: false } }
    await mount(<AgentSwitched sessionId="s" />)
    expect(text()).toContain('set by the agent')
    expect(button('Yes')).toBeUndefined()
  })
})

describe('a project or everything goes off', () => {
  const off = { mode: 'off', except: [] }
  const on = { mode: 'on', except: [] }
  const by = (agent: boolean) => ({ agent, at_ms: 1 })
  const said = () =>
    [...document.querySelectorAll('[data-toast-content]')].map(
      ({ textContent }) => textContent,
    )
  const open = () =>
    mount(
      <ToastProvider>
        <SwitchedToasts />
      </ToastProvider>,
    )

  it('is said with who did it as far as anybody knows', async () => {
    await open()
    await hear({ now: off, set_by: by(false) })
    expect(said()[0]).toContain('Notifications for everything are off')
    expect(said()[0]).toContain('Changed in the app or by a program.')
  })

  it('goes back to what stood there before the first change, and then is over', async () => {
    await open()
    await hear({ now: { ...on, except: [red] }, before: on, set_by: by(false) })
    await hear({ now: off, before: on, set_by: by(false) })
    await press(button('Undo'))
    expect(written()).toEqual([{ all: true, mode: 'on', except: [] }])
    await vi.waitFor(() => expect(said()).toEqual([]))
  })

  it('is over once another console switched it on', async () => {
    await open()
    await hear({ project_id: 'p', now: off, set_by: by(true) })
    expect(said()).toHaveLength(1)
    await hear({ project_id: 'p', now: on, set_by: by(false) })
    await vi.waitFor(() => expect(said()).toEqual([]))
  })

  it('is said of a chat where its questions are silent too', async () => {
    setChatCapabilitiesForTests({ notifications: true, quietNotices: true })
    await mount(
      <ToastProvider>
        <SwitchedToasts
          name={(id) => (id === 'build' ? 'A build' : undefined)}
        />
      </ToastProvider>,
    )
    const set_by = { agent: false, console: true, at_ms: 1 }
    const before = { ...off, set_by: { agent: true, console: false, at_ms: 0 } }
    await hear({
      session_id: 'build',
      before,
      now: off,
      questions: true,
      set_by,
    })
    expect(said()[0]).toContain(
      'Questions and approvals of “A build” are silent',
    )
    expect(said()[0]).toContain('Changed in the app or by a program.')
    await press(button('Undo'))
    expect(written()).toEqual([{ session_id: 'build', ...off }])
    await vi.waitFor(() => expect(said()).toEqual([]))
  })

  it('says of a project that its questions are silent too', async () => {
    setChatCapabilitiesForTests({ notifications: true, quietNotices: true })
    await open()
    await hear({
      project_id: 'p',
      now: off,
      questions: true,
      set_by: by(false),
    })
    expect(said()[0]).toContain('Questions and approvals are silent too.')
  })

  it('promises nothing about questions with an older harness', async () => {
    await open()
    await hear({
      session_id: 'c',
      now: off,
      questions: true,
      set_by: by(false),
    })
    expect(said()).toEqual([])
    await hear({
      project_id: 'q',
      now: off,
      questions: true,
      set_by: by(false),
    })
    expect(said()[0]).not.toContain('Questions')
  })

  it('is not said again by the page that silenced a side chat’s questions', async () => {
    setChatCapabilitiesForTests({ notifications: true, quietNotices: true })
    stored = {
      session_id: 'main',
      chat: newer('off', 'agent'),
      holds: { on: false },
    }
    const later = vi.spyOn(performance, 'now').mockReturnValue(0)
    await mount(
      <ToastProvider>
        <SwitchedToasts />
        <AgentSwitched sessionId="side" />
      </ToastProvider>,
    )
    later.mockReturnValue(1_000)
    await press(button('Yes'))
    expect(asked()).toEqual([{ session_id: 'main', at_ms: 7 }])
    await hear({
      session_id: 'main',
      now: off,
      questions: true,
      set_by: by(true),
    })
    expect(said()).toEqual([])
    later.mockRestore()
  })

  it('is not said of one chat, or of what this page did', async () => {
    await open()
    await hear({ session_id: 's', now: off, set_by: by(true) })
    await setSwitch({ project_id: 'own' }, { mode: 'off', except: [] })
    await hear({ project_id: 'own', now: off, set_by: by(false) })
    expect(said()).toEqual([])
  })
})

it('a topic is said in words', () => {
  expect(topicName('build-red')).toBe('Build red')
  expect(topicName('needs-you')).toBe('Questions and approvals')
  expect(topicName('constructor')).toBe('Constructor')
  // It would read like one of iii's.
  expect(topicName('finished-turns')).toBe('“finished-turns”')
})
