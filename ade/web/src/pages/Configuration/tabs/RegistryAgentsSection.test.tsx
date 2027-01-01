// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { AcpAgentRow } from '@/lib/backend/acp-sign-in'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import { setHarnessCatalogForTests } from '@/lib/harnesses'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

// acp-client: `answers` by function, a value, an error or what makes one.
const engine = vi.hoisted(() => ({
  calls: [] as [string, unknown][],
  changed: (_event: unknown) => {},
  connection: (_state: string) => {},
  offConnection: vi.fn(),
  offHandler: vi.fn(),
  offObserver: vi.fn(),
  observe: vi.fn(),
  answers: {} as Record<string, unknown>,
}))
vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    browserId: 'tab',
    on: (_id: string, handler: typeof engine.changed) => {
      engine.changed = handler
      return engine.offHandler
    },
    observe: engine.observe,
    addConnectionStateListener: (listener: typeof engine.connection) => {
      engine.connection = listener
      listener('connected')
      return engine.offConnection
    },
    call: async (fn: string, payload?: unknown) => {
      const name = fn.replace(/^acp-client::(registry::)?/, '')
      engine.calls.push([name, payload])
      if (!(name in engine.answers)) throw new Error(`no ${fn} in tests`)
      const answer = engine.answers[name]
      if (answer instanceof Error) throw answer
      return typeof answer === 'function' ? answer(payload) : answer
    },
  }),
}))

import { RegistryAgentsSection } from './RegistryAgentsSection'

const row = (id: string, more: object = {}) => ({
  id,
  name: id.toUpperCase(),
  version: '1.3.0',
  description: `About ${id}`,
  authors: ['Example Inc.'],
  harness: null,
  refusal: null,
  npm: false,
  present: false,
  ...more,
})
const PAGE = {
  ...row('one'),
  license: 'MIT',
  website: 'https://example.com/one',
  repository: 'javascript:alert(1)',
  computer: 'made-up-mac',
  program: {
    address: 'https://example.com/one.tar.gz?v=1',
    ends_at: 'https://files.example.com/one.tar.gz',
    size: 41_500_000,
    sha256: 'abc123',
    npm: null,
    folder: '/made/up/one/1.3.0-abc123',
    command: ['one', 'acp', 'two words'],
    env: { MADE_UP: 'yes' },
  },
  notes: ['It can do whatever you can.'],
  fingerprint: 'page-1',
}
const INSTALL = {
  id: 'one',
  name: 'ONE',
  version: '1.3.0',
  fingerprint: 'page-1',
  step: 'downloading',
  bytes: 0,
  size: 50 * 2 ** 20,
  problem: null,
  stopped: false,
  npm: false,
}
const version = (version: string) => ({
  name: 'ONE',
  version,
  fingerprint: `of-${version}`,
  address: `https://example.com/one-${version}.tar.gz`,
  signed: null,
  installed_at_ms: 1,
})
const agent = (more: object) => ({
  id: 'one',
  agent: 'reg-one',
  now: null,
  before: null,
  new: null,
  listed: null,
  npm: false,
  ...more,
})
const probed: AcpAgentRow = {
  agent: 'reg-one',
  harness: 'acp-reg-one',
  name: 'ONE',
  state: 'sign_in',
  detail: null,
  canSignIn: true,
  canSignOut: false,
  keptKey: false,
  why: null,
  note: null,
}

let root: Root | null = null
let host: HTMLElement | null = null
const onChanged = vi.fn()
const onSignIn = vi.fn()

async function settle(ms = 0) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms)
  })
}
async function render() {
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
  await act(async () =>
    root?.render(
      <TooltipProvider>
        <RegistryAgentsSection onChanged={onChanged} onSignIn={onSignIn} />
      </TooltipProvider>,
    ),
  )
  await settle(50)
}
const text = () => document.body.textContent ?? ''
function find(name: string, role = 'button'): HTMLElement | undefined {
  const all = document.querySelectorAll<HTMLElement>(
    role === 'button' ? 'button' : `[role=${role}]`,
  )
  return [...all].find(
    (e) => (e.getAttribute('aria-label') ?? e.textContent?.trim()) === name,
  )
}
async function click(name: string, role?: string) {
  const target = find(name, role)
  if (!target) throw new Error(`no ${name} in: ${text()}`)
  await act(async () => {
    target.dispatchEvent(
      new MouseEvent('pointerdown', { bubbles: true, button: 0 }),
    )
    target.dispatchEvent(
      new MouseEvent('mousedown', { bubbles: true, button: 0 }),
    )
    target.click()
  })
  await settle(50)
}
/** The dialog, with all agents of the list. */
async function openAll() {
  await click('Add an agent')
  await settle(50)
  const more = [...document.querySelectorAll('button')].find((b) =>
    b.textContent?.endsWith('more from the ACP registry'),
  )
  if (more) await click(more.textContent ?? '')
}
const called = (name: string) =>
  engine.calls.filter(([fn]) => fn === name).map(([, payload]) => payload)

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true })
  setChatCapabilitiesForTests({
    harnesses: true,
    agentSignIn: true,
    agentRegistry: true,
  })
  engine.calls = []
  engine.observe.mockReturnValue(engine.offObserver)
  engine.answers = {
    installed: { agents: [], installs: [] },
    list: { read_at_ms: 1, problem: null, more: 0, agents: [row('one')] },
    show: PAGE,
    install: INSTALL,
    status: INSTALL,
  }
})
afterEach(async () => {
  await act(async () => root?.unmount())
  host?.remove()
  document.body.innerHTML = ''
  vi.useRealTimers()
  vi.clearAllMocks()
  setChatCapabilitiesForTests(null)
  setHarnessCatalogForTests(null)
})

describe('adding an agent', () => {
  it('shows what would come and from where, and installs exactly that', async () => {
    await render()
    await openAll()
    expect(called('show')).toEqual([])
    await click('Add ONE')
    for (const fact of [
      'Example Inc.',
      'https://example.com/one.tar.gz?v=1',
      'https://files.example.com/one.tar.gz',
      '40 MB',
      'abc123',
      'made-up-mac',
      '/made/up/one/1.3.0-abc123',
      'one acp "two words"',
      'MADE_UP=yes',
      'It can do whatever you can.',
    ])
      expect(text()).toContain(fact)
    const links = [...document.querySelectorAll('a')].map((a) => a.href)
    expect(links).toEqual(['https://example.com/one'])
    expect(called('install')).toEqual([])
    expect(find('Install 1.3.0')?.dataset.agentConfirm).toBe(
      'Installs ONE 1.3.0 from https://example.com/one.tar.gz?v=1',
    )

    await click('Install 1.3.0')
    expect(called('install')).toEqual([{ id: 'one', fingerprint: 'page-1' }])
    engine.answers.status = { ...INSTALL, bytes: 20 * 2 ** 20 }
    await settle(800)
    expect(text()).toContain('20 MB of 50 MB')
    expect(text()).toContain('Downloading 1.3.0, 40 %')

    // Done: no chat uses it before the person says so.
    engine.answers.status = { ...INSTALL, step: 'done' }
    engine.answers.installed = {
      agents: [agent({ new: version('1.3.0') })],
      installs: [],
    }
    await settle(800)
    expect(text()).toContain('No chat uses it before you say so.')
    expect(called('seen')).toEqual([])
    engine.answers.seen = {}
    engine.answers['agents::probe'] = {
      agent: 'reg-one',
      harness: 'acp-reg-one',
      name: 'ONE',
      state: 'sign_in',
      can_sign_in: true,
    }
    engine.answers.installed = {
      agents: [agent({ now: version('1.3.0') })],
      installs: [],
    }
    const uses = [...document.querySelectorAll('[role=dialog] button')].find(
      (b) => b.textContent === 'Use it in chats',
    ) as HTMLElement
    expect(uses.dataset.agentConfirm).toBe(
      'Lets chats use ONE 1.3.0 from https://example.com/one-1.3.0.tar.gz',
    )
    await act(async () => uses.click())
    await settle(50)
    expect(called('seen')).toEqual([{ id: 'one', fingerprint: 'of-1.3.0' }])
    expect(onChanged).toHaveBeenCalled()
    await click('Sign in')
    expect(onSignIn).toHaveBeenCalledWith(probed)
  })

  it('says that nothing is started while npm looks inside', async () => {
    engine.answers.list = { agents: [row('one', { npm: true })] }
    engine.answers.show = () => new Promise(() => {})
    await render()
    await openAll()
    await click('Add ONE')
    expect(text()).toContain('Looking inside the package, nothing is started.')
    expect(find('Install 1.3.0')).toBeUndefined()
  })

  it('gives the reason and no button for one that can not be added', async () => {
    engine.answers.list = {
      agents: [
        row('one', { refusal: 'Its publisher names no checksum.' }),
        row('two'),
        row('three', { present: true }),
      ],
      more: 2,
      problem: 'It is away.',
      read_at_ms: 1,
    }
    engine.answers.installed = {
      agents: [agent({ id: 'two', now: version('1.3.0') })],
      installs: [],
    }
    await render()
    await openAll()
    expect(text()).toContain('Its publisher names no checksum.')
    expect(text()).toContain('It is away. This is the list of')
    expect(text()).toContain('2 more fit.')
    for (const name of ['ONE', 'TWO', 'THREE'])
      expect(find(`Add ${name}`)).toBeUndefined()
    expect(text()).toContain('Already here')
  })

  it.each([
    ['no command', { program: { ...PAGE.program, command: [] } }],
    ['a command it can’t read', { program: { ...PAGE.program, command: [1] } }],
    ['no checksum', { program: { ...PAGE.program, sha256: null } }],
    ['half of npm', { program: { ...PAGE.program, npm: { packages: 3 } } }],
    ['a strange variable', { program: { ...PAGE.program, env: { A: {} } } }],
    ['no notes', { notes: [] }],
    ['no program', { program: null }],
  ])('offers no install for a page with %s', async (_, hole) => {
    engine.answers.show = { ...PAGE, ...hole }
    await render()
    await openAll()
    await click('Add ONE')
    expect(text()).toContain('something the ADE cannot read')
    expect(find('Install 1.3.0')).toBeUndefined()
  })

  it('looks again when the page is another one by then', async () => {
    engine.answers.install = new Error('Something about this agent changed.')
    await render()
    await openAll()
    await click('Add ONE')
    await click('Install 1.3.0')
    expect(text()).toContain('Something about this agent changed.')
    expect(find('Install 1.3.0')).toBeUndefined()
    await click('Look again')
    expect(called('show')).toHaveLength(2)
    expect(find('Install 1.3.0')).toBeDefined()
  })
})

describe('an install that runs', () => {
  const running = (more: object) => ({
    agents: [],
    installs: [{ ...INSTALL, ...more }],
  })
  const rowOf = (id: string) =>
    document.querySelector(`[data-registry-agent=${id}]`)

  it('observes before reading and asks nothing while someone reads a warning', async () => {
    engine.answers.installed = running({ step: 'unsigned' })
    let readsWhenObserved = -1
    engine.observe.mockImplementationOnce(() => {
      readsWhenObserved = called('installed').length
      return engine.offObserver
    })
    await render()
    expect(readsWhenObserved).toBe(0)
    expect(engine.observe).toHaveBeenCalledWith(
      { function_id: 'acp-client::registry::on-changed' },
      expect.stringMatching(/::tab$/),
      undefined,
    )
    await settle(55_000)
    expect(called('installed')).toHaveLength(1)
    expect(called('status')).toHaveLength(0)
    expect(text()).toContain('It waits for your answer.')

    engine.answers.installed = running({ step: 'starting' })
    await act(async () => {
      engine.changed({
        ...INSTALL,
        step: 'starting',
        kind: 'step',
        event_id: 'a',
      })
    })
    expect(text()).toContain('Installing 1.3.0')
    expect(text()).not.toContain('It waits for your answer.')
    expect(called('installed')).toHaveLength(2)
    expect(engine.observe).toHaveBeenCalledTimes(1)
  })

  it('reads once on reconnect and releases the observer, handler and timers', async () => {
    await render()
    engine.answers.installed = running({ step: 'unsigned' })
    await act(async () => {
      engine.connection('reconnecting')
      engine.connection('connected')
      engine.connection('connected')
    })
    expect(called('installed')).toHaveLength(2)
    expect(text()).toContain('It waits for your answer.')
    await act(async () => root?.unmount())
    root = null
    expect(engine.offObserver).toHaveBeenCalledTimes(1)
    expect(engine.offHandler).toHaveBeenCalledTimes(1)
    expect(engine.offConnection).toHaveBeenCalledTimes(1)
    await settle(61_000)
    expect(called('installed')).toHaveLength(2)
    expect(called('status')).toHaveLength(0)
  })

  it('reads once a minute when an older worker cannot be observed', async () => {
    engine.observe.mockImplementationOnce(() => {
      throw new Error('No event')
    })
    engine.answers.installed = running({ step: 'checking' })
    await render()
    expect(engine.offHandler).toHaveBeenCalledTimes(1)
    engine.answers.installed = running({ step: 'unsigned' })
    await settle(55_000)
    expect(called('installed')).toHaveLength(1)
    await settle(6_000)
    expect(called('installed')).toHaveLength(2)
    expect(called('status')).toHaveLength(0)
    expect(text()).toContain('It waits for your answer.')
  })

  it('follows a missed last step to the version waiting for the person', async () => {
    engine.answers.installed = running({ step: 'starting' })
    await render()
    await click('Show the install of ONE')
    engine.answers.installed = {
      agents: [agent({ new: version('1.3.0') })],
      installs: [],
    }
    engine.answers.status = { ...INSTALL, step: 'done' }
    await settle(61_000)
    expect(text()).toContain('No chat uses it before you say so.')
    expect(called('seen')).toHaveLength(0)
  })

  it('reads a stored update without waiting for focus', async () => {
    engine.answers.installed = {
      agents: [agent({ now: version('1.2.0'), update_by_itself: true })],
      installs: [],
    }
    await render()
    const note = 'Version 1.3.0 failed its first start.'
    engine.answers.installed = {
      agents: [
        agent({
          now: version('1.2.0'),
          update_by_itself: false,
          update_note: note,
        }),
      ],
      installs: [],
    }
    await act(async () => {
      engine.changed({
        kind: 'stored',
        change: 'update_failed',
        id: 'one',
        event_id: 'b',
      })
    })
    expect(text()).toContain(note)
    expect(called('status')).toHaveLength(0)
  })

  it('finds another window’s install and ignores late bytes after it moved on', async () => {
    await render()
    engine.answers.installed = running({})
    await act(async () => engine.changed({}))
    let answer = (_: unknown) => {}
    engine.answers.status = new Promise((resolve) => {
      answer = resolve
    })
    await settle(800)
    expect(called('status')).toHaveLength(1)
    engine.answers.installed = running({ step: 'unsigned' })
    await act(async () => engine.changed({ kind: 'step', id: 'one' }))
    await act(async () => answer(INSTALL))
    await settle(2_000)
    expect(called('status')).toHaveLength(1)
    expect(text()).toContain('It waits for your answer.')
  })

  it('checks an install missing after a reconnect and lets the person dismiss it', async () => {
    engine.answers.installed = running({ step: 'unsigned' })
    await render()
    engine.answers.installed = { agents: [], installs: [] }
    engine.answers.status = { id: 'one', step: 'unknown' }
    await act(async () => {
      engine.connection('reconnecting')
      engine.connection('connected')
    })
    expect(called('status')).toEqual([{ id: 'one' }])
    expect(text()).toContain(
      'The agent worker doesn’t know this install any more',
    )
    await click('Dismiss the failed install of ONE')
    expect(rowOf('one')).toBeNull()
    expect(called('stop')).toHaveLength(0)
  })

  it('says in plain words why it failed', async () => {
    engine.answers.installed = running({})
    engine.answers.status = {
      ...INSTALL,
      step: 'failed',
      problem: 'The download doesn’t match its checksum.',
    }
    await render()
    await settle(800)
    await click('Show the install of ONE')
    expect(text()).toContain('ONE wasn’t installed')
    expect(text()).toContain('The download doesn’t match its checksum.')
    expect(text()).toContain('Nothing of it was kept.')

    // The page left and came back: it is still told, until it was read.
    await act(async () => root?.unmount())
    engine.answers.installed = running({ step: 'failed', problem: 'Why.' })
    engine.answers.stop = { ...INSTALL, step: 'failed' }
    await render()
    expect(text()).toContain('1.3.0 wasn’t installed. Why.')
    await click('Dismiss the failed install of ONE')
    expect(rowOf('one')).toBeNull()
    expect(called('stop')).toEqual([{ id: 'one', fingerprint: 'page-1' }])
  })

  it('waits for an answer about a program nobody signed', async () => {
    const unsigned = { ...INSTALL, step: 'unsigned' }
    engine.answers.installed = running({ step: 'unsigned' })
    engine.answers.status = unsigned
    engine.answers.answer = unsigned
    engine.answers.stop = { ...INSTALL, step: 'failed', stopped: true }
    // Begun in another window.
    await render()
    expect(text()).toContain('It waits for your answer.')
    await click('Show the install of ONE')
    expect(find('Start it anyway')?.dataset.agentConfirm).toBe(
      'Starts ONE, which nobody has signed',
    )
    await click('Start it anyway')
    expect(called('answer')).toEqual([
      { id: 'one', fingerprint: 'page-1', start: true },
    ])
    // The question isn't asked a second time while the worker goes on.
    expect(find('Don’t start it')).toBeUndefined()
    expect(text()).toContain('Starting it once')
    await click('Close')
    await click('Show the install of ONE')
    await click('Don’t start it')
    expect(called('stop')).toEqual([{ id: 'one', fingerprint: 'page-1' }])
    // The person's own choice is no failure.
    expect(rowOf('one')).toBeNull()
  })

  it('can be stopped, also in another window or with a lost answer', async () => {
    engine.answers.installed = running({})
    engine.answers.stop = { ...INSTALL, step: 'failed', stopped: true }
    await render()
    await click('Show the install of ONE')
    await click('Stop')
    expect(called('stop')).toEqual([{ id: 'one', fingerprint: 'page-1' }])
    expect(rowOf('one')).toBeNull()

    await act(async () => root?.unmount())
    await render()
    expect(rowOf('one')).not.toBeNull()
    engine.answers.status = { ...INSTALL, step: 'failed', stopped: true }
    await settle(800)
    expect(rowOf('one')).toBeNull()
  })

  it('that was done when Stop came is installed, also after a lost read', async () => {
    engine.answers.installed = running({})
    await render()
    await click('Show the install of ONE')
    engine.answers.stop = { ...INSTALL, step: 'done' }
    engine.answers.status = { ...INSTALL, step: 'done' }
    engine.answers.installed = new Error('No answer.')
    await click('Stop')
    await settle(800)
    expect(text()).toContain('Installing ONE')
    engine.answers.installed = {
      agents: [agent({ new: version('1.3.0') })],
      installs: [],
    }
    await settle(1600)
    expect(text()).toContain('No chat uses it before you say so.')
    expect(text()).not.toContain('Installing ONE')
  })

  it('that the worker forgot says so, and asks nobody anew by itself', async () => {
    engine.answers.installed = running({})
    await render()
    await click('Show the install of ONE')
    engine.answers.status = { id: 'one', step: 'unknown' }
    engine.answers.installed = { agents: [], installs: [] }
    await settle(800)
    expect(text()).toContain(
      'The agent worker doesn’t know this install any more',
    )
    expect(called('show')).toEqual([])
    await click('Look at it again')
    expect(called('show')).toHaveLength(1)
    // The worker knows nothing it could forget.
    expect(called('stop')).toEqual([])
  })

  it('goes on after an answer that failed or says nothing', async () => {
    engine.answers.installed = running({})
    await render()
    await click('Show the install of ONE')
    for (const lost of [new Error('No answer.'), null, {}]) {
      engine.answers.status = lost
      await settle(800)
      expect(text()).toContain('Installing ONE')
    }
  })

  it('goes on beside another one whose answer is lost', async () => {
    const two = { ...INSTALL, id: 'two', name: 'TWO' }
    engine.answers.installed = { agents: [], installs: [INSTALL, two] }
    engine.answers.status = (payload: { id: string }) =>
      payload.id === 'one'
        ? new Promise(() => {})
        : { ...two, bytes: 25 * 2 ** 20 }
    await render()
    await settle(1600)
    expect(rowOf('two')?.textContent).toContain('50 %')
  })

  it('closes no other agent’s page when Stop answers late', async () => {
    let answer = (_: unknown) => {}
    engine.answers.installed = running({})
    engine.answers.stop = () =>
      new Promise((resolve) => {
        answer = resolve
      })
    engine.answers.list = { agents: [row('two')] }
    engine.answers.show = { ...PAGE, id: 'two', name: 'TWO' }
    await render()
    await click('Show the install of ONE')
    await click('Stop')
    await click('Close')
    await openAll()
    await click('Add TWO')
    await act(async () => answer({ ...INSTALL, step: 'failed', stopped: true }))
    await settle(50)
    expect(find('Install 1.3.0')).toBeDefined()
    expect(rowOf('one')).toBeNull()
  })
})

it('asks the registry nothing while no agent of it is installed', async () => {
  await render()
  await settle(6_000)
  expect(called('list')).toEqual([])
  expect(called('show')).toEqual([])
})

describe('an installed agent', () => {
  beforeEach(() => {
    engine.answers.installed = {
      agents: [
        agent({
          now: version('1.2.0'),
          before: version('1.1.0'),
          listed: '1.3.0',
        }),
      ],
      installs: [],
    }
  })

  it('keeps manual updates with an older worker and hides the switch', async () => {
    await render()
    expect(find('Update ONE')).toBeDefined()
    expect(find('Update by itself – ONE', 'switch')).toBeUndefined()
  })

  it('sends only the chosen agent and current fingerprint and reads the choice back', async () => {
    let enabled = false
    engine.answers.installed = () => ({
      agents: [
        agent({ now: version('1.2.0'), update_by_itself: enabled }),
        agent({
          id: 'two',
          agent: 'reg-two',
          now: { ...version('2.0.0'), name: 'TWO' },
          update_by_itself: false,
        }),
      ],
      installs: [],
    })
    engine.answers.updates = (request: { enabled: boolean }) => {
      enabled = request.enabled
      return {}
    }
    await render()
    const label = 'Update by itself – ONE'
    const checked = (name: string) =>
      find(name, 'switch')?.getAttribute('aria-checked')
    expect(checked(label)).toBe('false')
    expect(text()).toContain(
      "Someone who takes over the publisher's account, or that of a package it uses, could send a version nobody looks at first.",
    )
    await click(label, 'switch')
    expect(called('updates')).toEqual([
      { id: 'one', fingerprint: 'of-1.2.0', enabled: true },
    ])
    expect(checked(label)).toBe('true')
    expect(checked('Update by itself – TWO')).toBe('false')
    await click(label, 'switch')
    expect(checked(label)).toBe('false')
    expect(called('install')).toEqual([])
  })

  it('reads a changed checksum notice when returning to Settings', async () => {
    let note: string | null = null
    engine.answers.installed = () => ({
      agents: [
        agent({
          now: version('1.2.0'),
          update_by_itself: true,
          update_note: note,
        }),
      ],
      installs: [],
    })
    await render()
    note = 'The checksum changed, so the three days start again.'
    await act(async () => {
      window.dispatchEvent(new Event('focus'))
    })
    await settle(50)
    expect(text()).toContain(note)
    expect(called('updates')).toEqual([])
  })

  it('keeps the saved choice when a switch fails', async () => {
    engine.answers.installed = {
      agents: [agent({ now: version('1.2.0'), update_by_itself: false })],
      installs: [],
    }
    engine.answers.updates = new Error('Another version came meanwhile.')
    await render()
    await click('Update by itself – ONE', 'switch')
    expect(text()).toContain('Another version came meanwhile.')
    expect(
      find('Update by itself – ONE', 'switch')?.getAttribute('aria-checked'),
    ).toBe('false')
  })

  it('shows when it updated, the previous version and the worker’s note', async () => {
    engine.answers.installed = {
      agents: [
        agent({
          now: { ...version('1.2.0'), updated_from: '1.1.0' },
          before: version('1.1.0'),
          update_by_itself: false,
          update_note: 'The first start failed, so iii turned updates off.',
        }),
      ],
      installs: [],
    }
    await render()
    expect(text()).toContain('Updated from 1.1.0')
    expect(host?.querySelector('time')?.dateTime).toBe(
      new Date(1).toISOString(),
    )
    expect(text()).toContain('The first start failed')
    await click('More for ONE')
    expect(find('Go back to 1.1.0', 'menuitem')).toBeDefined()
  })

  it('is updated through the same page', async () => {
    await render()
    expect(text()).toContain('1.2.0 → 1.3.0')
    await click('Update ONE')
    expect(text()).toContain('abc123')
    expect(find('Back')).toBeUndefined()
    await click('Update to 1.3.0')
    expect(called('install')).toEqual([{ id: 'one', fingerprint: 'page-1' }])
  })

  it('says for an update from npm too that nothing is started', async () => {
    engine.answers.installed = {
      agents: [agent({ now: version('1.2.0'), listed: '1.3.0', npm: true })],
      installs: [],
    }
    engine.answers.show = () => new Promise(() => {})
    await render()
    await click('Update ONE')
    expect(text()).toContain('Looking inside the package, nothing is started.')
  })

  it('has its new version once the worker has read the list', async () => {
    const now = { now: version('1.2.0') }
    engine.answers.installed = () => ({
      agents: [
        agent({ ...now, listed: called('list').length ? '1.3.0' : null }),
      ],
      installs: [],
    })
    await render()
    expect(called('list')).toEqual([{ limit: 1 }])
    expect(find('Update ONE')).toBeDefined()
  })

  it.each([
    ['ready', null, 'You can pick ONE for a new chat now.'],
    ['soon', 'It didn’t start.', 'It didn’t start.'],
    ['install', null, 'it isn’t ready'],
  ])('says after the yes how it is: %s', async (state, detail, says) => {
    engine.answers.installed = {
      agents: [agent({ new: version('1.3.0') })],
      installs: [],
    }
    engine.answers.seen = {}
    engine.answers['agents::probe'] = { ...probed, state, detail }
    await render()
    await click('Use it in chats: ONE')
    await click('Use it in chats')
    expect(text()).toContain(says)
    if (state !== 'ready') expect(text()).not.toContain('You can pick ONE')
  })

  it('that can’t be read says so, and is read again', async () => {
    const right = engine.answers.installed
    engine.answers.installed = new Error('The record can’t be read.')
    await render()
    expect(text()).toContain('The record can’t be read.')
    engine.answers.installed = right
    await settle(5_100)
    expect(text()).not.toContain('The record can’t be read.')
    expect(find('Update ONE')).toBeDefined()
  })

  it('is installed again in the same version, when its files are damaged', async () => {
    const now = version('1.3.0')
    engine.answers.installed = { agents: [agent({ now })], installs: [] }
    await render()
    await click('More for ONE')
    await click('Install again', 'menuitem')
    expect(text()).toContain('Install ONE again')
    expect(text()).not.toContain('→')
    // Installed by now, and it waits for the person.
    engine.answers.status = { ...INSTALL, step: 'done' }
    engine.answers.installed = {
      agents: [agent({ now, new: { ...now, fingerprint: 'page-1' } })],
      installs: [],
    }
    await click('Install 1.3.0 again')
    expect(called('install')).toEqual([{ id: 'one', fingerprint: 'page-1' }])
    await settle(2_100)
    expect(text()).toContain('1.3.0 was installed again')
    expect(text()).not.toContain('go back to')
    expect(find('Use the new files')).toBeDefined()
  })

  it('that could not be installed again says that the old files stay', async () => {
    const now = version('1.3.0')
    const failed = { ...INSTALL, step: 'failed', problem: 'Why.' }
    engine.answers.installed = {
      agents: [agent({ now, before: { ...now, fingerprint: 'older' } })],
      installs: [failed],
    }
    engine.answers.status = failed
    await render()
    expect(text()).toContain('1.3.0 wasn’t installed again. Why.')
    await click('More for ONE')
    expect(find('Go back to the files from before', 'menuitem')).toBeDefined()
    await click('Show the install of ONE')
    expect(text()).toContain('ONE wasn’t installed again')
    expect(text()).toContain('The files from before stay as they are.')
    await click('Look at it again')
    expect(text()).toContain('Install ONE again')
    expect(find('Install 1.3.0 again')).toBeDefined()
  })

  it('says that its files were changed, with the way out beside it', async () => {
    const now = version('1.3.0')
    engine.answers.installed = {
      agents: [agent({ now, changed: true })],
      installs: [],
    }
    await render()
    expect(text()).toContain('Its files were changed, so it doesn’t start.')
    await click('Install again: ONE')
    expect(text()).toContain('Install ONE again')
    expect(called('show')).toHaveLength(1)
  })

  it('promises nothing about files that were changed', async () => {
    const next = { ...version('1.3.0'), fingerprint: 'page-1' }
    engine.answers.installed = {
      agents: [agent({ now: version('1.2.0'), new: next, changed: true })],
      installs: [],
    }
    await render()
    expect(text()).toContain('1.2.0 doesn’t start: its files were changed.')
    await click('Switch to 1.3.0: ONE')
    expect(text()).toContain('Open chats take it with their next message.')
    expect(text()).not.toContain('go back to')
  })

  it('offers no second way beside an update or a version that waits', async () => {
    const now = version('1.2.0')
    for (const more of [{ listed: '1.3.0' }, { new: version('1.3.0') }]) {
      engine.answers.installed = {
        agents: [agent({ now, ...more })],
        installs: [],
      }
      await render()
      await click('More for ONE')
      expect(find('Remove', 'menuitem')).toBeDefined()
      expect(find('Install again', 'menuitem')).toBeUndefined()
      await act(async () => root?.unmount())
      host?.remove()
    }
  })

  it('goes back to the version before', async () => {
    engine.answers.back = {}
    await render()
    await click('More for ONE')
    await click('Go back to 1.1.0', 'menuitem')
    expect(called('back')).toEqual([{ id: 'one', fingerprint: 'of-1.1.0' }])
    expect(onChanged).toHaveBeenCalled()
  })

  it('says after a removal what stays, until it is installed again', async () => {
    const both = engine.answers.installed as { agents: object[] }
    const two = { ...both.agents[0], id: 'two', agent: 'reg-two' }
    const now = version('1.0.0')
    engine.answers.installed = {
      installs: [],
      agents: [...both.agents, { ...two, now: { ...now, name: 'TWO' } }],
    }
    engine.answers.remove = () => {
      engine.answers.installed = {
        installs: [],
        agents: [{ ...two, now: { ...now, name: 'TWO' } }],
      }
      return { note: 'Its key stays in iii’s secrets.' }
    }
    await render()
    await click('More for ONE')
    await click('Remove', 'menuitem')
    await click('Remove')
    expect(text()).toContain('ONE is removed')
    expect(text()).toContain('Its key stays in iii’s secrets.')

    engine.answers.installed = { installs: [], agents: both.agents }
    engine.answers.remove = new Error('Could not save it.')
    await click('More for TWO')
    await click('Remove', 'menuitem')
    await click('Remove')
    expect(text()).not.toContain('ONE is removed')
  })

  it('is removed only after a yes, and says when that fails', async () => {
    engine.answers.remove = new Error('Could not save it.')
    await render()
    await click('More for ONE')
    await click('Remove', 'menuitem')
    expect(text()).toContain('Remove ONE?')
    await click('Keep it')
    expect(called('remove')).toEqual([])
    await click('More for ONE')
    await click('Remove', 'menuitem')
    await click('Remove')
    expect(called('remove')).toEqual([{ id: 'one' }])
    expect(text()).toContain('Could not save it.')
  })
})
