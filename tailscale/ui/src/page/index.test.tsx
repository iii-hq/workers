// @vitest-environment jsdom

import { act, type ButtonHTMLAttributes, type ComponentProps, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TailscalePage } from './index'

;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

vi.mock('@iii-dev/console-ui', () => {
  const Passthrough = ({ children }: { children?: ReactNode }) => <>{children}</>
  const names = ['Badge', 'Card', 'CardBody', 'CardHeader', 'Chip', 'List', 'PageBody', 'PageMain', 'PageShell', 'PageSidebar']
  const tables = ['Table', 'TableBody', 'TableCell', 'TableFrame', 'TableHead', 'TableHeader', 'TableRow', 'TableViewport']
  return {
    ...Object.fromEntries([...names, ...tables].map((name) => [name, Passthrough])),
    Button: ({ children, disabled, onClick }: ButtonHTMLAttributes<HTMLButtonElement>) => (
      <button type="button" disabled={disabled} onClick={onClick}>
        {children}
      </button>
    ),
    ConfirmDialog: () => null,
    EmptyState: ({ title, action }: { title: string; action?: { label: string } }) => (
      <p>
        {title} {action && `[${action.label}]`}
      </p>
    ),
    IconButton: ({ label, disabled, onClick }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) => (
      <button type="button" disabled={disabled} onClick={onClick}>
        {label}
      </button>
    ),
    Input: ({ value, onChange, ...props }: { value: string; onChange: (next: string) => void }) => (
      <input {...props} value={value} onChange={(event) => onChange(event.target.value)} />
    ),
    ListItem: ({ label, onClick }: { label: string; onClick: () => void }) => (
      <button type="button" onClick={onClick}>
        {label}
      </button>
    ),
    PageHeader: ({ actions }: { actions: ReactNode }) => <>{actions}</>,
    SegmentedControl: ({ options, onChange }: { options: { value: string; label: string }[]; onChange: (next: string) => void }) =>
      options.map((option) => (
        <button key={option.value} type="button" onClick={() => onChange(option.value)}>
          {option.label}
        </button>
      )),
    Select: () => null,
    Skeleton: () => <i>loading</i>,
    StatusDot: () => null,
    StatusPanel: ({ headline, detail }: { headline: string; detail?: string }) => (
      <p role="status">
        {headline}: {detail}
      </p>
    ),
    uiClasses: {},
  }
})

const route = (port: number) => ({ mode: 'serve', host: 'box', port, path: '/', target: 'http://127.0.0.1:1', url: `https://box:${port}/` })

const answers = (): Record<string, unknown> => ({
  'tailscale::status': {
    installed: true,
    online: true,
    backend_state: 'Running',
    tailscale_ips: [],
    health: [],
    peer_count: 0,
    online_peer_count: 0,
    ingress_node_count: 0,
    funnel_allowed: true,
    routes: [route(443), route(8443)],
  },
  'tailscale::configuration': { allow_funnel: true, default_https_port: 8443, console_url: '', node_guard: null, node_guard_required: false },
  'tailscale::dns::status': { magic_dns: true, resolvers: [], search_domains: [], split_dns_routes: [], cert_domains: [] },
  'tailscale::peers::list': { peers: [], hidden_ingress_count: 0 },
  'tailscale::exit-node::list': { exit_nodes: [], current: 'router' },
  'tailscale::prefs::get': {
    accept_routes: false,
    accept_dns: true,
    exit_node_allow_lan_access: false,
    ssh: false,
    webclient: false,
    shields_up: false,
    advertise_routes: [],
    advertise_exit_node: false,
    auto_update_check: true,
    auto_update_apply: true,
  },
  'tailscale::file::targets': { targets: [] },
  'tailscale::accounts::list': { accounts: [{ id: 'a1', account: 'me@example.com', tailnet: 'example.com', selected: false }] },
  'tailscale::lock::status': { enabled: true },
  'tailscale::version': { version: '1.98.0', long: '1.98.0-long', upstream: '1.98.1' },
})

let root: Root
let page: HTMLDivElement

beforeEach(() => {
  page = document.body.appendChild(document.createElement('div'))
  root = createRoot(page)
})

afterEach(async () => {
  await act(async () => root.unmount())
  page.remove()
})

/** Does `work`, then lets the calls it started answer and the page follow them. */
async function settled(work: () => void) {
  await act(async () => work())
  for (let turn = 0; turn < 4; turn += 1) {
    await act(async () => new Promise<void>((done) => setTimeout(done, 0)))
  }
}

/** Opens the page on a worker that gives `changes` in place of its usual answers; an `Error` is a refusal. */
async function open(changes: Record<string, unknown> = {}) {
  const now = { ...answers(), ...changes }
  const call = vi.fn(async (id: string) => {
    if (now[id] instanceof Error) throw now[id]
    return now[id]
  })
  const props = { host: { iii: { call } } } as unknown as ComponentProps<typeof TailscalePage>
  await settled(() => root.render(<TailscalePage {...props} />))
  return { call, now }
}

const guarded = (node_guard: unknown, more = {}) => ({
  'tailscale::configuration': { allow_funnel: true, default_https_port: 8443, console_url: '', node_guard, ...more },
})
const button = (text: string) => {
  const found = [...page.querySelectorAll('button')].filter((one) => one.textContent === text)
  expect(found, text).toHaveLength(1)
  return found[0]
}
const click = (text: string) => settled(() => button(text).click())
const panels = () => [...page.querySelectorAll('[role="status"]')].map((one) => one.textContent)
/** The switch of a preference: `Turn on` or `Turn off` behind its label. */
const pref = (label: string) =>
  [...page.querySelectorAll('.ts-pref')].find((row) => row.textContent?.startsWith(label))?.querySelector('button') as HTMLButtonElement

describe('what the node guard refuses', () => {
  it('leaves everything on without a guard', async () => {
    await open()
    expect(button('Disconnect from tailnet').disabled).toBe(false)
    await click('Settings')
    expect(pref('Shields up').disabled).toBe(false)
    expect(panels()).toEqual([])
  })

  it('leaves everything on while the configuration cannot be read', async () => {
    await open({ 'tailscale::configuration': new Error('no answer') })
    await click('Account')
    expect(button('Sign in to another account').disabled).toBe(false)
    expect(button('Update now').disabled).toBe(false)
    expect(panels().join()).not.toContain('node_guard')
  })

  it('switches off what is not allowed and says why once in each section', async () => {
    await open(guarded({ ports: [8443], allow: ['prefs', 'login'] }))
    const why = ["Some changes are switched off here: This worker's node_guard setting does not allow it, whoever asks."]
    expect(button('Disconnect from tailnet').disabled).toBe(true)
    expect(button('Stop https://box:443/').disabled).toBe(true)
    expect(button('Stop https://box:8443/').disabled).toBe(false)
    expect(panels()).toEqual(why)

    await click('Settings')
    expect(pref('Tailscale SSH server').disabled).toBe(false)
    expect(pref('Shields up').disabled).toBe(true)
    expect(pref('Offer this device').disabled).toBe(true)
    expect(pref('LAN access').disabled).toBe(true)
    expect(pref('Automatic updates').disabled).toBe(false) // on, and turning it off needs no more
    expect(button('Save').disabled).toBe(false)
    expect(panels()).toEqual(why)

    await click('Account')
    expect(button('Sign in to another account').disabled).toBe(false)
    expect(button('Log out').disabled).toBe(true)
    expect(button('Switch').disabled).toBe(true)
    expect(button('Check for updates').disabled).toBe(false)
    expect(button('Update now').disabled).toBe(true)
    expect(button('Bug report').disabled).toBe(true)
    expect(panels()).toEqual(why)

    await click('Devices')
    expect(panels()).toEqual([])
  })

  it('publishes on the ports it names, and to the internet only when it says so', async () => {
    await open(guarded({ ports: [8443], allow: [] }))
    await click('Share')
    expect(page.textContent).toContain('This worker may use 8443.')
    expect(button('Create link').disabled).toBe(false)
    await click('Public internet')
    expect(button('Create public link…').disabled).toBe(true)
    // In its place, and not at the top as well for the route on 443.
    expect(panels()).toEqual([expect.stringContaining('Funnel is locked: This worker')])
  })

  it('says what is wrong with a guard that has a mistake', async () => {
    await open(guarded({ ports: [], allow: [], problem: '`allow` is not a list' }, { node_guard_required: true }))
    await click('Share')
    expect(button('Create link').disabled).toBe(true)
    expect(panels()).toEqual([expect.stringContaining('The node guard has a mistake: `allow` is not a list.')])
    expect(panels()[0]).toContain('and restart the worker')
  })
})

describe('the Account section', () => {
  it('shows each part that can be read, and says in its place which cannot', async () => {
    const { now } = await open({ 'tailscale::accounts::list': new Error('profiles access denied') })
    await click('Account')
    expect(panels()).toEqual(['The accounts could not be read: profiles access denied'])
    expect(page.textContent).not.toContain('No account signed in')
    expect(page.textContent).toContain('1.98.0-long')
    expect(page.textContent).toContain('Enabled')

    now['tailscale::accounts::list'] = answers()['tailscale::accounts::list']
    now['tailscale::lock::status'] = new Error('no lock here')
    now['tailscale::version'] = new Error('no answer')
    await click('Reload accounts')
    expect(panels()).toEqual([])
    expect(page.textContent).toContain('me@example.com')
    expect(page.textContent).toContain('Could not be read: no lock here')
    expect(page.textContent).toContain('Could not be read: no answer')
    expect(page.textContent).not.toContain('up to date')
  })
})
