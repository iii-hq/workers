// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import type { RunningServer } from '@/lib/backend/servers'
import {
  type ChatCapabilities,
  setChatCapabilitiesForTests,
} from '@/lib/chat-capabilities'
import { resetFoldedGroups } from '@/lib/context-groups'
import { resetRunningServersForTests } from '@/lib/running-servers'
import type { Conversation } from '@/types/chat'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

const engine = vi.hoisted(() => ({
  servers: [] as unknown[],
  supported: true,
  readAt: 1,
  /** Which `localhost` the ide worker is on, and the browser worker. */
  localhost: undefined as string | undefined,
  browserLocalhost: undefined as string | undefined,
  jobs: {} as Record<string, unknown>,
  stopError: null as unknown,
  jobError: null as unknown,
  calls: [] as [string, unknown][],
  observed: [] as { source: unknown; target: string }[],
  handlers: new Map<string, (payload: unknown) => void>(),
  connection: { wsUrl: 'ws://localhost:3113/ws' } as {
    wsUrl: string
    engineUrl?: string
  },
  openPanel: vi.fn(),
}))

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: () =>
    Promise.resolve({
      browserId: 'tab',
      connection: engine.connection,
      call: (fn: string, payload: Record<string, unknown>) => {
        engine.calls.push([fn, payload])
        if (fn === 'shell::servers::list')
          return Promise.resolve({
            servers: engine.servers,
            supported: engine.supported,
            read_at_ms: engine.readAt++,
            localhost: engine.localhost,
          })
        if (fn === 'shell::servers::stop')
          return engine.stopError
            ? Promise.reject(engine.stopError)
            : Promise.resolve({ state: 'gone' })
        if (fn === 'shell::status') {
          const job = engine.jobs[payload.job_id as string]
          return job
            ? Promise.resolve({ job })
            : Promise.reject(
                engine.jobError ??
                  Object.assign(new Error('no such job'), { code: 'S211' }),
              )
        }
        if (fn === 'browser::sessions::list')
          return Promise.resolve({
            sessions: [],
            localhost: engine.browserLocalhost,
          })
        if (fn === 'browser::sessions::start')
          return Promise.resolve({ session_id: 'b7' })
        if (fn === 'session::get')
          return Promise.resolve(
            payload.session_id === 'old'
              ? { meta: { session_id: 'old', title: 'Old chat' } }
              : null,
          )
        if (fn === 'ade::context::list') return Promise.resolve({ items: [] })
        return Promise.reject(new Error(fn))
      },
      on: (id: string, handler: (payload: unknown) => void) => {
        engine.handlers.set(id, handler)
        return () => engine.handlers.delete(id)
      },
      observe: (source: { function_id: string }, target: string) => {
        const entry = { source, target }
        engine.observed.push(entry)
        return () => engine.observed.splice(engine.observed.indexOf(entry), 1)
      },
    }),
}))
vi.mock('@/lib/panel-context', () => ({ requestPanelOpen: engine.openPanel }))

import { ChatContextPanel } from './ChatContextPanel'

/** Two keys of `iii_processes::localhost_key`. */
const HERE = '0f1a3c52-6b7d-4e21-9a55-3d0c8e7f1b24-4026531840'
const THERE = 'c4b09e1d-2f38-47a6-8d13-5e6fa1720c9b-4026531840'

const server = (
  port: number,
  extra: Partial<RunningServer> = {},
): RunningServer => ({
  id: `s-${port}`,
  port,
  host: '127.0.0.1',
  url: `http://localhost:${port}`,
  name: 'vite',
  folder: '/work/web',
  started_at_ms: port,
  session_id: 'main',
  from: 'agent',
  can_stop: true,
  ...extra,
})
const chat = (id: string, extra: Partial<Conversation> = {}): Conversation => ({
  id,
  title: id,
  model: null,
  messages: [],
  createdAt: 1,
  updatedAt: 1,
  ...extra,
})

let root: Root | null = null
let view: HTMLElement
const settle = () =>
  act(async () => {
    for (let i = 0; i < 4; i += 1)
      await new Promise((resolve) => setTimeout(resolve, 0))
  })

async function render({
  active = true,
  capabilities = { servers: true, browser: true },
  phone = false,
}: {
  active?: boolean
  capabilities?: Partial<ChatCapabilities>
  phone?: boolean
} = {}) {
  await act(async () => setChatCapabilitiesForTests(capabilities))
  if (!root) {
    view = document.body.appendChild(document.createElement('div'))
    root = createRoot(view)
  }
  await act(async () =>
    root?.render(
      <TooltipProvider delay={0}>
        <ChatContextPanel
          conversation={chat('main')}
          conversations={[
            chat('main'),
            chat('sub', { title: 'Reviewer', parentId: 'main' }),
            chat('other', { title: 'Other chat' }),
          ]}
          connectionState="connected"
          observers={[]}
          onDisposeObserver={() => {}}
          onOpenConversation={() => {}}
          shellAvailable={false}
          githubAvailable={false}
          active={active}
          phone={phone}
        />
      </TooltipProvider>,
    ),
  )
  await settle()
}

const watched = () =>
  engine.observed.filter(
    ({ source }) =>
      (source as { function_id: string }).function_id ===
      'shell::servers::on-changed',
  )
/** The worker says that something changed; `still` are the ids it names. */
async function changed(servers: RunningServer[], still = servers) {
  engine.servers = servers
  const handler = engine.handlers.get(
    watched()[0]?.target.replace(/::tab$/, '') ?? '',
  )
  await act(async () => handler?.({ servers: still }))
  await settle()
}
const section = () =>
  view.querySelector<HTMLElement>('section[aria-label="Servers"]')
const text = () => section()?.textContent ?? ''
const button = (name: string) =>
  [...document.querySelectorAll('button')].find(
    (el) => (el.getAttribute('aria-label') ?? el.textContent)?.trim() === name,
  )
const click = async (name: string, init: MouseEventInit = {}) => {
  const target = button(name)
  expect(target, name).toBeDefined()
  await act(
    async () =>
      void target?.dispatchEvent(
        new MouseEvent('click', { bubbles: true, cancelable: true, ...init }),
      ),
  )
  await settle()
}
const called = (fn: string) =>
  engine.calls.filter(([id]) => id === fn).map(([, payload]) => payload)

beforeEach(() => {
  window.localStorage.clear()
  resetFoldedGroups()
  resetRunningServersForTests()
  Object.assign(engine, {
    servers: [],
    supported: true,
    readAt: 1,
    localhost: undefined,
    browserLocalhost: undefined,
    jobs: {},
    stopError: null,
    jobError: null,
    calls: [],
    observed: [],
    connection: { wsUrl: 'ws://localhost:3113/ws' },
  })
  engine.handlers.clear()
  engine.openPanel.mockReset()
  vi.stubGlobal('open', vi.fn())
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  document.body.innerHTML = ''
  setChatCapabilitiesForTests(null)
  vi.unstubAllGlobals()
})

describe('the servers of a chat', () => {
  it("lists the chat's own and its sub-agents', the others under a fold", async () => {
    engine.servers = [
      server(5173),
      server(5174, { session_id: 'sub' }),
      server(3000, { session_id: 'other', name: 'next' }),
      server(3001, { session_id: 'old', name: 'astro' }),
      server(3002, { session_id: 'lost', name: 'rails' }),
      server(5432, {
        session_id: undefined,
        from: undefined,
        name: 'postgres',
        host: '0.0.0.0',
      }),
    ]
    await render()
    expect(button('Open vite on 5173')?.textContent).toContain('Agent · web')
    expect(button('Open vite on 5174')?.textContent).toContain('Reviewer · web')
    expect(text()).toContain('More on this machine · 4')
    expect(text()).not.toContain('postgres')
    await click('More on this machine · 4')
    expect(button('Open next on 3000')?.textContent).toContain(
      'from Other chat',
    )
    // Not in this page's list: looked up, and only then called deleted.
    expect(button('Open astro on 3001')?.textContent).toContain('from Old chat')
    expect(button('Open rails on 3002')?.textContent).toContain(
      'from a deleted chat',
    )
    expect(button('Open postgres on 5432')?.textContent).toContain(
      'reachable from the network',
    )
    expect(view.textContent).not.toContain('Nothing gathered yet')
  })

  it('takes no card for what no chat started, and one for what a chat left behind', async () => {
    const postgres = server(5432, { session_id: undefined, name: 'postgres' })
    engine.servers = [postgres]
    await render()
    expect(section()).toBeNull()
    await changed([postgres, server(3000, { session_id: 'other' })])
    expect(text()).toContain('More on this machine · 2')
  })

  it('leaves out a port that has no name', async () => {
    const { name: _, ...unnamed } = server(8080, { session_id: undefined })
    engine.servers = [server(5173), unnamed as RunningServer]
    await render()
    expect(button('Open vite on 5173')).toBeDefined()
    expect(text()).not.toContain('More on this machine')
  })

  it('has one row for a program on two ports', async () => {
    const together = { started_at_ms: 7, also_ends: [24678] }
    engine.servers = [
      server(5173, together),
      server(24678, { ...together, also_ends: [5173] }),
      server(8080, { also_ends: [9090] }),
    ]
    await render()
    expect(section()?.querySelectorAll('[aria-label^="Stop"]')).toHaveLength(2)
    expect(button('Stop 5173 and 24678')).toBeDefined()
    expect(button('Stop 8080 and 9090')).toBeDefined()
    await click('Open vite on 24678')
    expect(called('browser::sessions::start')).toEqual([
      { url: 'http://localhost:24678', preview: false },
    ])
  })

  it('has a row, and a stop, for each of two alike that end apart', async () => {
    // Started by one command in the same second, each in a group of its own.
    const alike = { started_at_ms: 7 }
    engine.servers = [
      server(5173, { ...alike, group: '71-7' }),
      server(5174, { ...alike, group: '72-7' }),
      // Nobody can read the groups of these.
      server(6000, alike),
      server(6001, alike),
      server(7000, { ...alike, group: '73-7', also_ends: [7001] }),
      server(7001, { ...alike, group: '73-7', also_ends: [7000] }),
    ]
    await render()
    for (const port of [5173, 5174, 6000, 6001])
      expect(button(`Stop vite on ${port}`), `${port}`).toBeDefined()
    expect(button('Stop 7000 and 7001')).toBeDefined()
  })

  it('reads and observes only while the panel is in sight', async () => {
    await render({ active: false })
    expect(watched()).toHaveLength(0)
    expect(called('shell::servers::list')).toHaveLength(0)
    await render()
    expect(watched()).toMatchObject([{ source: { args: { all: true } } }])
    expect(called('shell::servers::list')).toEqual([{ all: true }])
    await render({ active: false })
    expect(watched()).toHaveLength(0)
  })

  it('stops reading when its item is hidden', async () => {
    window.localStorage.setItem('iii-context-hidden', '["servers"]')
    engine.servers = [server(5173)]
    await render()
    expect(section()).toBeNull()
    expect(watched()).toHaveLength(0)
  })

  it('is not there without the function, or where ports cannot be read', async () => {
    await render({ capabilities: {} })
    expect(called('shell::servers::list')).toHaveLength(0)
    engine.supported = false
    await render()
    expect(section()).toBeNull()
  })

  it('has a chip on the phone', async () => {
    engine.servers = [server(5173)]
    await render({ phone: true })
    expect(
      view.querySelector('[data-context-chip="servers"]')?.textContent,
    ).toBe('Servers1')
  })
})

describe('opening a server', () => {
  beforeEach(() => {
    engine.servers = [server(5173)]
  })

  it("opens in iii's browser, and with Cmd or Ctrl in the person's own", async () => {
    await render()
    await click('Open vite on 5173')
    expect(engine.openPanel).toHaveBeenCalledWith({
      pageId: 'browser',
      context: { sessionId: 'b7' },
    })
    expect(window.open).not.toHaveBeenCalled()
    await click('Open vite on 5173', { metaKey: true })
    await click('Open vite on 5173', { ctrlKey: true })
    expect(window.open).toHaveBeenCalledTimes(2)
    expect(window.open).toHaveBeenCalledWith(
      'http://localhost:5173',
      '_blank',
      'noopener,noreferrer',
    )
    expect(engine.openPanel).toHaveBeenCalledOnce()
  })

  it.each([
    [{ wsUrl: 'wss://box.example.com/ws' }],
    [{ wsUrl: 'ws://localhost:3113/ws', engineUrl: 'ws://engine:49134' }],
  ])(
    "never opens another computer's localhost here: %o",
    async (connection) => {
      engine.connection = connection
      await render()
      expect(button('Open vite on 5173')?.title).not.toContain('for your own')
      await click('Open vite on 5173', { metaKey: true })
      expect(window.open).not.toHaveBeenCalled()
      expect(engine.openPanel).toHaveBeenCalledOnce()
    },
  )

  it("opens nothing in iii's browser when that is on another machine", async () => {
    engine.localhost = HERE
    engine.browserLocalhost = THERE
    await render()
    expect(called('browser::sessions::list')).toEqual([])
    await click('Open vite on 5173')
    expect(called('browser::sessions::list')).toHaveLength(1)
    expect(called('browser::sessions::start')).toEqual([])
    expect(engine.openPanel).not.toHaveBeenCalled()
    expect(section()?.querySelector('[role="alert"]')?.textContent).toContain(
      "iii's browser runs on another machine or in another container",
    )
    // The person's own is another matter.
    await click('Open vite on 5173', { metaKey: true })
    expect(window.open).toHaveBeenCalledOnce()
  })

  it.each([
    ['both are on the same machine', HERE, HERE],
    ["the browser worker doesn't say", HERE, undefined],
    ["the ide worker doesn't say", undefined, HERE],
  ])("opens in iii's browser when %s", async (_, servers, browser) => {
    engine.localhost = servers
    engine.browserLocalhost = browser
    await render()
    await click('Open vite on 5173')
    expect(called('browser::sessions::start')).toHaveLength(1)
    expect(engine.openPanel).toHaveBeenCalledOnce()
    expect(section()?.querySelector('[role="alert"]')).toBeNull()
  })

  it('says what is missing when there is no iii browser over there', async () => {
    engine.connection = { wsUrl: 'wss://box.example.com/ws' }
    await render({ capabilities: { servers: true } })
    await click('Open vite on 5173')
    expect(window.open).not.toHaveBeenCalled()
    expect(section()?.querySelector('[role="alert"]')?.textContent).toContain(
      'Install the browser worker',
    )
  })
})

describe('stopping a server', () => {
  it('stops the one that was clicked, and one that is gone is no error', async () => {
    engine.servers = [server(5173), server(5174)]
    await render()
    await click('Stop vite on 5174')
    expect(called('shell::servers::stop')).toEqual([{ id: 's-5174' }])
    expect(document.querySelector('[role="alertdialog"]')).toBeNull()
    expect(section()?.querySelector('[role="alert"]')).toBeNull()
  })

  it('asks first where no chat started it, naming program and folder', async () => {
    engine.servers = [
      server(5173),
      server(5432, {
        session_id: undefined,
        from: undefined,
        name: 'postgres',
        folder: '/srv/data',
        ask_first: true,
      }),
    ]
    await render()
    await click('More on this machine · 1')
    await click('Stop postgres on 5432')
    const dialog = document.querySelector('[role="alertdialog"]')
    expect(dialog?.textContent).toContain('Stop postgres on 5432?')
    expect(dialog?.textContent).toContain('/srv/data')
    expect(called('shell::servers::stop')).toEqual([])
    await click('Stop')
    expect(called('shell::servers::stop')).toEqual([
      { id: 's-5432', asked: true },
    ])
  })

  it.each([
    ['other', '“Other chat”'],
    ['old', '“Old chat”'],
    ['lost', 'a deleted chat'],
  ])(
    "asks before it stops another chat's, naming that chat: %s",
    async (session_id, chat) => {
      engine.servers = [
        server(5174, { session_id: 'sub' }),
        server(3000, { session_id, name: 'next', folder: '/work/shop' }),
      ]
      await render()
      await click('More on this machine · 1')
      await click('Stop next on 3000')
      expect(called('shell::servers::stop')).toEqual([])
      const dialog = document.querySelector('[role="alertdialog"]')?.textContent
      expect(dialog).toContain('Stop next on 3000?')
      expect(dialog).toContain(
        `It runs in /work/shop. It was started from ${chat}.`,
      )
      await click('Stop')
      expect(called('shell::servers::stop')).toEqual([
        { id: 's-3000', asked: true },
      ])
    },
  )

  it("stops a sub-agent's with one click", async () => {
    engine.servers = [server(5174, { session_id: 'sub' })]
    await render()
    await click('Stop vite on 5174')
    expect(called('shell::servers::stop')).toEqual([{ id: 's-5174' }])
  })

  it('asks when only the worker knew that it has to', async () => {
    engine.servers = [server(5173)]
    engine.stopError = { code: 'ask_first', message: 'ask the person' }
    await render()
    await click('Stop vite on 5173')
    expect(
      document.querySelector('[role="alertdialog"]')?.textContent,
    ).toContain('Stop vite on 5173?')
  })

  it('says why one cannot be stopped, and does nothing', async () => {
    const why_not = 'It runs in one process group with an agent.'
    engine.servers = [server(5173, { can_stop: false, why_not })]
    await render()
    const stop = button('Stop vite on 5173')
    expect(stop?.getAttribute('aria-disabled')).toBe('true')
    await click('Stop vite on 5173')
    expect(called('shell::servers::stop')).toEqual([])
    await act(async () => stop?.focus())
    await vi.waitFor(() => expect(document.body.textContent).toContain(why_not))
  })

  it('keeps an error on the row', async () => {
    engine.servers = [server(5173)]
    engine.stopError = { code: 'S216', message: 'it did not end' }
    await render()
    await click('Stop vite on 5173')
    await changed([server(5173), server(5174)])
    expect(section()?.querySelector('[role="alert"]')?.textContent).toContain(
      'it did not end',
    )
  })
})

describe('a server that ends', () => {
  const inJob = server(5173, { job_id: 'job-1' })

  it('keeps its row while it restarts itself', async () => {
    engine.servers = [server(5173)]
    await render()
    // The list has lost it, the event still has it.
    await changed([server(5174)], [server(5173), server(5174)])
    expect(button('Open vite on 5173')).toBeDefined()
    const again = server(5173, { id: 's-new', started_at_ms: 99 })
    await changed([again, server(5174)], [server(5173), server(5174)])
    expect(
      section()?.querySelectorAll('[aria-label="Open vite on 5173"]'),
    ).toHaveLength(1)
    await changed([server(5174)], [server(5174)])
    expect(button('Open vite on 5173')).toBeUndefined()
  })

  it('ignores an answer that is older than the last one', async () => {
    engine.readAt = 10
    await render()
    engine.readAt = 5
    await changed([server(5173)])
    expect(section()).toBeNull()
  })

  it('stays as stopped by itself, with its last lines, until it is closed', async () => {
    engine.servers = [inJob]
    engine.jobs['job-1'] = {
      status: 'failed',
      started_at_ms: 1,
      finished_at_ms: new Date(2026, 0, 2, 14, 2).getTime(),
      stdout: 'one\ntwo\nout of memory\n',
    }
    await render()
    await changed([])
    expect(text()).toMatch(/stopped by itself, (14:02|02:02)/)
    expect(text()).not.toContain('out of memory')
    const row = [...(section()?.querySelectorAll('button') ?? [])].find((el) =>
      el.textContent?.includes('stopped by itself'),
    )
    await act(async () => row?.click())
    expect(text()).toContain('out of memory')
    await click('Dismiss vite on 5173')
    expect(section()).toBeNull()
  })

  it('takes that back when it runs again', async () => {
    engine.servers = [inJob]
    engine.jobs['job-1'] = { status: 'finished', started_at_ms: 1 }
    await render()
    await changed([])
    expect(text()).toContain('stopped by itself')
    await changed([server(5173, { id: 's-new', job_id: 'job-2' })])
    expect(text()).not.toContain('stopped by itself')
    expect(button('Open vite on 5173')).toBeDefined()
  })

  it('is asked about again when its record could not be read', async () => {
    engine.servers = [inJob]
    engine.jobError = new Error('Invocation timeout')
    await render()
    await changed([])
    expect(section()).toBeNull()
    engine.jobs['job-1'] = { status: 'finished', started_at_ms: 1 }
    await act(() =>
      vi.waitFor(() => expect(text()).toContain('stopped by itself'), {
        timeout: 4_000,
      }),
    )
  })

  it('has no row for its end while it runs again on another of its ports', async () => {
    engine.servers = [inJob, server(5174, { job_id: 'job-1' })]
    engine.jobs['job-1'] = { status: 'finished', started_at_ms: 1 }
    await render()
    await changed([server(5174, { id: 's-new', job_id: 'job-2' })])
    expect(button('Open vite on 5174')).toBeDefined()
    expect(text()).not.toContain('stopped by itself')
  })

  it('just goes when somebody stopped it, or nobody knows', async () => {
    engine.servers = [
      inJob,
      server(5174, { job_id: 'job-2' }),
      server(5175),
      server(5176, { job_id: 'job-3' }),
    ]
    engine.jobs['job-1'] = { status: 'killed', started_at_ms: 1 }
    // `npm run dev &`: the command had ended before its server was stopped.
    engine.jobs['job-3'] = {
      status: 'finished',
      started_at_ms: 1,
      stopped_by: 'user',
    }
    await render()
    await changed([])
    expect(section()).toBeNull()
  })
})
