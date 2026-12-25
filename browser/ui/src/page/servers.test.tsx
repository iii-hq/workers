// @vitest-environment jsdom

import type { Host } from '@iii-dev/console-ui'
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { BrowserSessionInfo } from '../lib/browser'
import { noteBrowserLocalhost, type RunningServer, resetServers } from '../lib/running-servers'
import { resetVisibleChats } from '../lib/visible-chat'
import { NewTabServers } from './NewTabServers'
import { ServerBar } from './ServerBar'
import { serverNews } from './server-news'

vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const Press = ({ children, onClick }: { children?: ReactNode; onClick?: () => void }) => (
    <button type="button" onClick={onClick}>
      {children}
    </button>
  )
  return {
    Button: Press,
    List: Plain,
    ListGroup: Plain,
    ListGroupLabel: ({ children }: { children?: ReactNode }) => <h3>{children}</h3>,
    ListItem: ({
      label,
      description,
      onClick,
    }: {
      label: ReactNode
      description: ReactNode
      onClick: () => void
    }) => (
      <Press onClick={onClick}>
        {label}: {description}
      </Press>
    ),
    StatusPanel: ({ headline }: { headline: ReactNode }) => <p>{headline}</p>,
  }
})

const DEV = 'http://localhost:5173/'
const server = (port: number, more: Partial<RunningServer> = {}): RunningServer => ({
  id: `run1-${port}`,
  port,
  url: `http://localhost:${port}`,
  name: 'vite',
  folder: '/work/shop',
  ...more,
})
let nextTab = 0
/** A tab nobody has seen before; `loaded_ms` is its first page. */
const newTab = (more: Partial<BrowserSessionInfo> = {}) =>
  ({
    session_id: `b${++nextTab}`,
    url: DEV,
    active: true,
    loaded_ms: 1,
    ...more,
  }) as BrowserSessionInfo

/** The engine with an `ide` worker, whose servers the test starts and stops. */
let running: RunningServer[] = []
let readAt = 0
const handlers = new Set<(payload: unknown) => void>()
const answer = (servers: readonly RunningServer[]) => ({
  servers,
  supported: true,
  read_at_ms: ++readAt,
  localhost: 'here',
})
const call = vi.fn(async (id: string, input: { session_id?: string }) => {
  if (id === 'shell::servers::list') return answer(running)
  if (id === 'session::get')
    return { meta: { metadata: input.session_id === 'agent' ? { parent_session_id: 'A' } : {} } }
  return null
})
const host = {
  iii: {
    browserId: 'x',
    call,
    on: (_: string, handler: (payload: unknown) => void) => {
      handlers.add(handler)
      return () => handlers.delete(handler)
    },
    observe: () => () => {},
    addConnectionStateListener: () => () => {},
  },
} as unknown as Host

/** The machine runs `servers` from now on, and the event says so, without the
 * chats. */
async function runs(...servers: RunningServer[]) {
  running = servers
  const event = answer(servers.map(({ session_id: _, ...rest }) => rest))
  await act(async () => {
    for (const handler of [...handlers]) handler(event)
  })
}

const roots: { root: Root; el: HTMLElement }[] = []
function aWindow() {
  const el = document.createElement('div')
  document.body.append(el)
  const root = createRoot(el)
  roots.push({ root, el })
  return { el, show: (node: ReactNode) => act(async () => root.render(node)) }
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  resetServers()
  resetVisibleChats()
  noteBrowserLocalhost('here')
  running = []
  call.mockClear()
})
afterEach(() => {
  for (const { root, el } of roots.splice(0)) {
    act(() => root.unmount())
    el.remove()
  }
  expect(handlers.size).toBe(0)
  vi.unstubAllGlobals()
})

describe('the servers on an empty tab', () => {
  const open = vi.fn()
  const list = (more: Partial<Parameters<typeof NewTabServers>[0]> = {}) => (
    <NewTabServers host={host} chat="A" on onOpen={open} {...more} />
  )
  const text = (el: HTMLElement) =>
    [...el.querySelectorAll('h3, button')].map((node) => node.textContent)

  it('are this chat’s first, a sub-agent’s too, then the rest of the machine', async () => {
    const { el, show } = aWindow()
    running = [
      server(3000, { name: 'next', folder: '/work/shop/' }),
      server(4000, { session_id: 'agent' }),
      server(5173, { session_id: 'A' }),
      server(8080, { session_id: 'B', name: undefined, folder: undefined }),
    ]
    await show(list())
    expect(text(el)).toEqual([
      'Running in this chat',
      'localhost:4000: vite in shop',
      'localhost:5173: vite in shop',
      'More on this machine',
      'localhost:3000: next in shop',
      'localhost:8080: Listening',
    ])
    act(() => el.querySelectorAll('button')[1].click())
    expect(open).toHaveBeenCalledWith('http://localhost:5173')
  })

  it('come and go with the event', async () => {
    const { el, show } = aWindow()
    await show(list())
    expect(el.innerHTML).toBe('')
    await runs(server(5173, { session_id: 'B' }))
    expect(text(el)).toEqual(['Running on this machine', 'localhost:5173: vite in shop'])
    await runs()
    expect(el.innerHTML).toBe('')
  })

  it('are not asked for off screen, or for a tab on another machine', async () => {
    const { el, show } = aWindow()
    running = [server(5173)]
    await show(list({ on: false }))
    await show(list({ otherLocalhost: true }))
    expect(call).not.toHaveBeenCalled()
    expect(el.innerHTML).toBe('')
  })
})

describe('whether a page’s own server runs', () => {
  const from = [server(5173)]

  it('is told by the run, the program and its project', () => {
    expect(serverNews(from, [server(5173)])).toBeNull()
    expect(serverNews(from, [])).toBe('gone')
    expect(serverNews(from, [server(5173, { id: 'run2' })])).toBe('back')
    expect(serverNews(from, [server(5173, { id: 'run2', name: 'next' })])).toBe('other')
    expect(serverNews(from, [server(5173, { id: 'run2', folder: '/work/blog' })])).toBe('other')
    // Two programs share the port, and one of them is still the page's.
    expect(serverNews(from, [server(5173, { id: 'x', name: 'sshd' }), server(5173)])).toBeNull()
  })

  it('takes two programs nobody can name for two', () => {
    const nameless = { name: undefined, folder: undefined }
    const old = [server(5173, nameless)]
    expect(serverNews(old, [server(5173, { ...nameless, id: 'run2' })])).toBe('other')
  })
})

describe('the line over the page', () => {
  const onOpen = vi.fn()
  const onReload = vi.fn()
  const bar = (session: BrowserSessionInfo, on = true) => (
    <ServerBar host={host} session={session} on={on} onOpen={onOpen} onReload={onReload} />
  )
  const button = (el: HTMLElement) => el.querySelector('button')
  beforeEach(() => {
    onOpen.mockClear()
    onReload.mockClear()
  })

  it('says in every window that the server went and came back, and reloads for nobody', async () => {
    const [a, b] = [aWindow(), aWindow()]
    const tab = newTab()
    running = [server(5173)]
    for (const { show } of [a, b]) await show(bar(tab))
    for (const { el } of [a, b]) expect(el.textContent).toBe('')

    await runs()
    for (const { el } of [a, b]) {
      expect(el.textContent).toBe('The server on localhost:5173 is gone')
      expect(button(el)).toBeNull()
    }
    await runs(server(5173, { id: 'run2' }))
    for (const { el } of [a, b])
      expect(el.textContent).toBe('The server on localhost:5173 is backReload')
    expect(onReload).not.toHaveBeenCalled()
    act(() => button(a.el)?.click())
    expect(onReload).toHaveBeenCalledTimes(1)

    // The worker says that the page was loaded again.
    for (const { show } of [a, b]) await show(bar({ ...tab, loaded_ms: 2 }))
    for (const { el } of [a, b]) expect(el.textContent).toBe('')
  })

  it('keeps the live region mounted, so that its words are read', async () => {
    const { el, show } = aWindow()
    running = [server(5173)]
    await show(bar(newTab()))
    const region = el.querySelector('[role="status"]')
    expect(region).not.toBeNull()
    await runs()
    expect(el.querySelector('[role="status"]')).toBe(region)
    expect(region?.textContent).toContain('is gone')
  })

  it('says nothing over a page from another port that just loaded', async () => {
    const { el, show } = aWindow()
    const tab = newTab()
    running = [server(5173)]
    await show(bar(tab))
    await runs()
    expect(el.textContent).toContain('localhost:5173 is gone')
    // The list is slower than the page.
    const next = { ...tab, url: 'http://localhost:3000/', loaded_ms: 2 }
    await show(bar(next))
    expect(el.textContent).toBe('')
    await runs(server(8080))
    expect(el.textContent).toBe('')
    await runs(server(3000))
    await runs()
    expect(el.textContent).toBe('The server on localhost:3000 is gone')
  })

  it('stays while the app goes to another of its views', async () => {
    const { el, show } = aWindow()
    const tab = newTab()
    running = [server(5173)]
    await show(bar(tab))
    await runs()
    await show(bar({ ...tab, url: `${DEV}cart` }))
    expect(el.textContent).toContain('is gone')
  })

  it('says nothing of a page that was loaded again while nobody looked', async () => {
    const tab = newTab()
    const first = aWindow()
    running = [server(5173)]
    await first.show(bar(tab))
    await runs()
    await first.show(null)
    // Off screen the server came back and the page was loaded from it.
    running = [server(5173, { id: 'run2' })]
    await first.show(bar({ ...tab, loaded_ms: 2 }))
    expect(first.el.textContent).toBe('')
  })

  it('remembers a page while the person looks at another tab', async () => {
    const tab = newTab()
    const { el, show } = aWindow()
    running = [server(5173)]
    await show(bar(tab))
    await show(null)
    running = []
    await show(bar(tab))
    expect(el.textContent).toContain('is gone')
  })

  it('does not take another program on the port for the page’s own', async () => {
    const { el, show } = aWindow()
    running = [server(5173)]
    await show(bar(newTab()))
    await runs()
    await runs(server(5173, { id: 'run2', folder: '/work/blog' }))
    expect(el.textContent).toBe('Another program is on localhost:5173 now')
    expect(button(el)).toBeNull()
  })

  it('does not call a server gone that the list never had', async () => {
    const { el, show } = aWindow()
    await show(bar(newTab()))
    await runs(server(3000))
    expect(el.textContent).toBe('')
  })

  it('says what the tab waits for, and leaves the opening to the worker', async () => {
    const { el, show } = aWindow()
    await show(bar(newTab({ awaited: { url: DEV, trying: true, form_sent: false } })))
    expect(el.textContent).toBe('Nothing answers on localhost:5173 yet')
    await runs(server(5173))
    expect(onOpen).not.toHaveBeenCalled()
    expect(call.mock.calls.filter(([id]) => id.startsWith('browser::'))).toEqual([])
  })

  it('offers to try again once the tab has given up, and to open what a form was sent to', async () => {
    const { el, show } = aWindow()
    await show(bar(newTab({ awaited: { url: DEV, trying: false, form_sent: false } })))
    expect(el.textContent).toBe('Nothing answered on localhost:5173 for 5 minutesTry again')
    const form = { url: `${DEV}order`, trying: false, form_sent: true }
    await show(bar(newTab({ awaited: form })))
    expect(el.textContent).toBe('Nothing answered on localhost:5173Open')
    act(() => button(el)?.click())
    expect(onOpen.mock.calls).toEqual([[form.url]])
  })

  it('says nothing over a tab that sleeps, or is on another machine', async () => {
    for (const more of [{ active: false }, { other_localhost: true }]) {
      const { el, show } = aWindow()
      const tab = newTab()
      running = [server(5173)]
      await show(bar(tab))
      await runs()
      expect(el.textContent).toContain('is gone')
      await show(bar({ ...tab, ...more }))
      expect(el.textContent).toBe('')
    }
  })
})
