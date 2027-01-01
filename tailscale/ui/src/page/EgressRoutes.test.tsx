// @vitest-environment jsdom

import type { Host, PanelContextEvent } from '@iii-dev/console-ui'
import { act, type ButtonHTMLAttributes, type HTMLAttributes, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { RouteExitNode, RouteSummary } from '../lib/egress'
import { EgressRoutes, useRouteFocus } from './EgressRoutes'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@iii-dev/console-ui', () => {
  const Passthrough = ({ children }: { children?: ReactNode }) => <>{children}</>
  return {
    Badge: Passthrough,
    Button: ({ children, disabled, onClick }: ButtonHTMLAttributes<HTMLButtonElement>) => (
      <button type="button" disabled={disabled} onClick={onClick}>
        {children}
      </button>
    ),
    Card: (props: HTMLAttributes<HTMLDivElement>) => <div {...props} />,
    CardBody: Passthrough,
    CardHeader: Passthrough,
    EmptyState: ({ title }: { title: string }) => <p>{title}</p>,
    IconButton: () => null,
    Select: ({
      value,
      options,
      placeholder,
      onChange,
    }: {
      value?: string
      options: { value: string; label: string }[]
      placeholder?: string
      onChange: (next: string) => void
    }) => (
      <select value={value ?? ''} onChange={(event) => onChange(event.target.value)}>
        <option value="">{placeholder}</option>
        {options.map((option) => (
          <option key={option.value} value={option.value}>
            {option.label}
          </option>
        ))}
      </select>
    ),
    Skeleton: () => null,
    StatusDot: () => null,
    StatusPanel: ({ headline, detail }: { headline: string; detail?: string }) => (
      <p>
        {headline}: {detail}
      </p>
    ),
  }
})

/** Does `work`, then lets the calls it started answer and the page follow them. */
async function settled(work: () => void) {
  await act(async () => work())
  for (let turn = 0; turn < 4; turn += 1) {
    await act(async () => new Promise<void>((done) => setTimeout(done, 0)))
  }
}

const node = (name: string, change: Partial<RouteExitNode> = {}): RouteExitNode => ({
  name,
  dns_name: `${name}.example.ts.net`,
  addresses: [],
  online: true,
  in_use: false,
  listed_as: null,
  ...change,
})

const route = (name: string, change: Partial<RouteSummary> = {}): RouteSummary => ({
  route: name,
  exit_nodes: ['router'],
  on_down: 'fail-closed',
  locked: false,
  proxy: 'socks5h://127.0.0.1:1055',
  state: { up: true, reason: null, exit_node: { name: 'router', online: true, in_use: true } },
  ...change,
})

/** The worker as the page sees it: what it answers can be changed, and `changed` is its event. */
function worker(routes: RouteSummary[]) {
  const handlers = new Map<string, () => void>()
  const observed: string[] = []
  const now = {
    routes,
    nodes: [node('router', { listed_as: 'router', in_use: true }), node('office', { online: false })] as RouteExitNode[],
    hangs: null as string | null,
    waitForNodes: null as Promise<void> | null,
    /** When set, the routes are answered only once it resolves. */
    slow: null as Promise<void> | null,
    /** Why the routes cannot be read. */
    unread: null as string | null,
    refuses: null as string | null,
    /** What a change that is accepted does. */
    saved: () => {},
  }
  const call = vi.fn(async (id: string, payload?: Record<string, unknown>) => {
    if (id === 'tailscale::egress::routes::list') {
      await now.slow
      if (now.unread) throw new Error(now.unread)
      return { routes: structuredClone(now.routes) }
    }
    if (id === 'tailscale::egress::exit-nodes::list') {
      if (payload?.route === now.hangs) return new Promise(() => {})
      const nodes = now.nodes
      await now.waitForNodes
      return { route: payload?.route, exit_nodes: nodes, reason: null }
    }
    if (now.refuses) throw new Error(now.refuses)
    // As the worker does it: nothing is written over a list other than the one expected.
    const stored = now.routes.find((other) => other.route === payload?.route)
    if (JSON.stringify(stored?.exit_nodes) !== JSON.stringify(payload?.expected_exit_nodes)) throw new Error('changed meanwhile')
    now.saved()
    return {}
  })
  const iii = {
    browserId: 'b1',
    call,
    on: (id: string, handler: () => void) => {
      handlers.set(id, handler)
      return () => handlers.delete(id)
    },
    observe: (source: string) => {
      observed.push(source)
      return () => {}
    },
  }
  const changed = () => settled(() => handlers.get('iii::tailscale-ui::egress-routes')?.())
  return { host: { iii } as unknown as Host, call, now, observed, changed }
}

let root: Root
let page: HTMLDivElement
const scrolled = vi.fn()

beforeEach(() => {
  page = document.body.appendChild(document.createElement('div'))
  root = createRoot(page)
  Element.prototype.scrollIntoView = scrolled
})

afterEach(async () => {
  await act(async () => root.unmount())
  page.remove()
  scrolled.mockClear()
})

const render = (element: ReactNode) => settled(() => root.render(element))
const show = (host: Host) => render(<EgressRoutes host={host} focus={null} onShown={() => {}} />)
const card = (name: string) => page.querySelector<HTMLElement>(`[data-route="${name}"]`)
const picker = () => page.querySelector('select') as HTMLSelectElement
const button = () => page.querySelector('button') as HTMLButtonElement
const label = () => picker().selectedOptions[0]?.textContent
const choose = (value: string) =>
  settled(() => {
    picker().value = value
    picker().dispatchEvent(new Event('change', { bubbles: true }))
  })
const apply = () => settled(() => button().click())

describe('an egress route on the page', () => {
  it('shows where its traffic leaves, and follows the event that says it changed', async () => {
    const { host, now, observed, changed } = worker([route('home')])
    await show(host)
    expect(observed).toEqual(['tailscale::egress::on-changed'])
    expect(card('home')?.textContent).toContain('Up')
    expect(label()).toBe('router')
    expect([...picker().options].map((option) => option.textContent)).toContain('office (offline)')

    now.routes[0].state = { up: false, reason: 'exit node `router` is offline', exit_node: { name: 'router', online: false, in_use: true } }
    await changed()
    expect(card('home')?.textContent).toContain('Down')
    expect(card('home')?.textContent).toContain('exit node `router` is offline')
    expect(card('home')?.textContent).toContain('nowhere while it is down')
  })

  it('does not wait for a route whose node does not answer', async () => {
    const { host, now } = worker([route('home'), route('stuck')])
    now.hangs = 'stuck'
    await show(host)
    expect(card('stuck')?.textContent).toContain('Up')
    expect(card('home')?.querySelector('select')).not.toBeNull()
  })

  it('puts the chosen exit node first and keeps the others', async () => {
    const { host, call, now, changed } = worker([route('home')])
    await show(host)
    expect(button().disabled).toBe(true)
    await choose('office.example.ts.net')
    expect(button().disabled).toBe(false)
    now.saved = () => {
      now.routes[0].exit_nodes = ['office.example.ts.net', 'router']
      now.nodes = [node('router', { listed_as: 'router' }), node('office', { listed_as: 'office.example.ts.net' })]
    }
    await apply()
    expect(call).toHaveBeenCalledWith('tailscale::egress::routes::set', {
      route: 'home',
      exit_nodes: ['office.example.ts.net', 'router'],
      expected_exit_nodes: ['router'],
    })
    // The setting arrived: it is the current one, with nothing left to apply.
    expect(label()).toBe('office')
    expect(button().disabled).toBe(true)

    // The choice is not kept: a change somebody else makes shows.
    now.routes[0].exit_nodes = ['router', 'office.example.ts.net']
    await changed()
    expect(label()).toBe('router')
  })

  it('says why a change was refused', async () => {
    const { host, now } = worker([route('home')])
    now.refuses = 'refused: route `home` is locked'
    await show(host)
    await choose('office.example.ts.net')
    await apply()
    expect(page.textContent).toContain('The exit node was not changed: refused: route `home` is locked')
  })

  it('reads the routes again when somebody else changed them meanwhile, so that applying again keeps what was added', async () => {
    const { host, call, now } = worker([route('home')])
    const saved = vi.fn()
    now.saved = saved
    await show(host)
    await choose('office.example.ts.net')
    now.routes[0].exit_nodes = ['router', 'hub']
    await apply()
    expect(saved).not.toHaveBeenCalled()
    expect(page.textContent).toContain('The exit node was not changed: changed meanwhile')

    await apply()
    expect(call).toHaveBeenCalledWith('tailscale::egress::routes::set', {
      route: 'home',
      exit_nodes: ['office.example.ts.net', 'router', 'hub'],
      expected_exit_nodes: ['router', 'hub'],
    })
    expect(saved).toHaveBeenCalledTimes(1)
    expect(page.textContent).not.toContain('The exit node was not changed')

    now.routes = []
    await apply()
    expect(saved).toHaveBeenCalledTimes(1)
    expect(page.textContent).toContain('No egress routes')
  })

  it('reports nothing once somebody else has set the same exit node', async () => {
    const { host, now } = worker([route('home')])
    await show(host)
    await choose('office.example.ts.net')
    now.routes[0].exit_nodes = ['office', 'router']
    now.nodes = [node('router', { listed_as: 'router' }), node('office', { listed_as: 'office' })]
    const saved = vi.fn()
    now.saved = saved
    await apply()
    expect(saved).not.toHaveBeenCalled()
    expect(label()).toBe('office')
    expect(button().disabled).toBe(true)
    expect(page.textContent).not.toContain('The exit node was not changed')
  })

  it.each(['change', 'refusal'])('waits for the current node names after a %s', async (trigger) => {
    const { host, now, call, changed } = worker([route('home')])
    const dns = 'office.example.ts.net'
    await show(host)
    await choose(dns)
    let finish = () => {}
    now.waitForNodes = new Promise((resolve) => {
      finish = resolve
    })
    now.routes[0].exit_nodes = [dns, 'router']
    now.nodes = [node('office', { listed_as: dns }), node('router', { listed_as: 'router' })]
    if (trigger === 'refusal') {
      now.refuses = 'conflict: settings changed'
      await apply()
      now.refuses = null
      expect(page.textContent).toContain('conflict: settings changed')
    } else {
      await changed()
    }
    const writes = () => call.mock.calls.filter(([id]) => id === 'tailscale::egress::routes::set')
    const count = writes().length
    expect(picker().value).toBe(dns)
    expect(button().disabled).toBe(true)
    await apply()
    await settled(finish)
    expect(writes()).toHaveLength(count)
    expect(button().disabled).toBe(true)
    expect(page.textContent).not.toContain('conflict: settings changed')

    now.routes[0].exit_nodes = ['router', dns]
    await changed()
    await choose(dns)
    expect(button().disabled).toBe(false)
    await apply()
    expect(writes().at(-1)?.[1]?.exit_nodes).toEqual([dns, 'router'])
  })

  it('discards a node answer overtaken by another route read', async () => {
    const { host, now, changed } = worker([route('home')])
    await show(host)
    await choose('office.example.ts.net')
    let finish = () => {}
    now.waitForNodes = new Promise((resolve) => {
      finish = resolve
    })
    now.nodes = [node('gone')]
    await changed()
    expect(button().disabled).toBe(true)
    now.waitForNodes = null
    now.nodes = [node('router', { listed_as: 'router' }), node('office', { listed_as: 'office' })]
    now.routes[0].exit_nodes = ['router', 'office']
    await changed()
    expect(button().disabled).toBe(false)
    await settled(finish)
    expect(label()).toBe('office')
    expect(button().disabled).toBe(false)
  })

  it('drops a choice whose device no longer offers itself', async () => {
    const { host, now, changed } = worker([route('home')])
    await show(host)
    await choose('office.example.ts.net')
    now.nodes = now.nodes.slice(0, 1)
    await changed()
    expect(label()).toBe('router')
    expect(button().disabled).toBe(true)
  })

  it('names an exit node in the settings that cannot be used', async () => {
    const { host } = worker([route('home', { exit_nodes: ['gone'] })])
    await show(host)
    expect(label()).toBe('gone (cannot be used now)')
  })

  it('offers no choice for a locked route, and does not ask its node', async () => {
    const { host, call } = worker([route('home', { locked: true })])
    await show(host)
    expect(page.textContent).toContain('This route is locked')
    expect(page.querySelector('select')).toBeNull()
    expect(call.mock.calls.map(([id]) => id)).toEqual(['tailscale::egress::routes::list'])
  })
})

describe('opening the page at a route', () => {
  /** The page's own part: a section that is shown once a request comes. */
  function Page({ host, request, open }: { host: Host; request: PanelContextEvent; open: () => void }) {
    const [focus, shown] = useRouteFocus(request, open)
    return <EgressRoutes host={host} focus={focus} onShown={shown} />
  }
  const request = (id: number, route = 'office'): PanelContextEvent => ({
    id,
    pageId: 'tailscale',
    context: { section: 'egress-routes', route },
  })

  it('brings the route into view once for each request', async () => {
    const { host, changed } = worker([route('home'), route('office')])
    const open = vi.fn()
    await render(<Page host={host} request={request(1)} open={open} />)
    expect(open).toHaveBeenCalledTimes(1)
    expect(scrolled).toHaveBeenCalledTimes(1)
    expect(document.activeElement).toBe(card('office'))

    // Neither a change of a route nor opening the page again repeats it.
    await changed()
    await render(<Page key="again" host={host} request={request(1)} open={open} />)
    expect(open).toHaveBeenCalledTimes(1)
    expect(scrolled).toHaveBeenCalledTimes(1)

    await render(<Page key="again" host={host} request={request(2)} open={open} />)
    expect(open).toHaveBeenCalledTimes(2)
    expect(scrolled).toHaveBeenCalledTimes(2)
  })

  /** The page with nothing asked for yet, and a way to ask for the route `office`. */
  const opened = async (routes: RouteSummary[]) => {
    const { host, now, changed } = worker(routes)
    const open = () => {}
    const ask = (request: PanelContextEvent) => render(<Page host={host} request={request} open={open} />)
    await ask({ id: 10, pageId: 'tailscale', context: null })
    return { now, changed, ask }
  }
  const none = 'There is no egress route named office'

  it('waits for a route that the read under way brings', async () => {
    const { now, changed, ask } = await opened([route('home')])
    let answer = () => {}
    now.slow = new Promise((done) => {
      answer = done
    })
    now.routes = [route('home'), route('office')]
    await changed()
    await ask(request(11))
    expect(scrolled).not.toHaveBeenCalled()
    expect(page.textContent).not.toContain(none)
    await settled(answer)
    expect(scrolled).toHaveBeenCalledTimes(1)
    expect(document.activeElement).toBe(card('office'))
  })

  it('finds a route that was added without the page hearing of it yet', async () => {
    const { now, ask } = await opened([route('home')])
    now.routes = [route('home'), route('office')]
    await ask(request(12))
    expect(document.activeElement).toBe(card('office'))
    expect(page.textContent).not.toContain(none)
  })

  it('says that there is no such route, until there is one', async () => {
    const { now, changed, ask } = await opened([route('home')])
    await ask(request(13))
    expect(page.textContent).toContain(none)

    now.unread = 'timed out'
    await changed()
    expect(page.textContent).toContain('The egress routes could not be read: timed out')
    expect(page.textContent).not.toContain(none)

    now.unread = null
    now.routes = [route('home'), route('office')]
    await changed()
    expect(page.textContent).not.toContain(none)
    now.routes = [route('home')]
    await changed()
    expect(page.textContent).not.toContain(none)
    expect(scrolled).not.toHaveBeenCalled()
  })

  it('says so for the route asked for last, also when the one before is there by now', async () => {
    const { now, ask } = await opened([route('home')])
    await ask(request(15))
    expect(page.textContent).toContain(none)
    now.routes = [route('home'), route('office')]
    await ask(request(16, 'cabin'))
    expect(page.textContent).toContain('There is no egress route named cabin')
    expect(page.textContent).not.toContain(none)
  })

  it('keeps a request while the routes cannot be read', async () => {
    const { now, changed, ask } = await opened([route('home')])
    now.unread = 'timed out'
    await changed()
    await ask(request(14))
    expect(page.textContent).not.toContain(none)
    now.unread = null
    now.routes = [route('home'), route('office')]
    await changed()
    expect(document.activeElement).toBe(card('office'))
  })
})
