// @vitest-environment jsdom
import { act, type ReactNode } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

vi.mock('@iii-dev/console-ui', () => {
  const Plain = ({ children }: { children?: ReactNode }) => <div>{children}</div>
  const known = {
    uiClasses: new Proxy({}, { get: () => '' }),
    ListItem: ({ label, onClick, selected }: { label: string; onClick?: () => void; selected?: boolean }) => (
      <button type="button" data-selected={selected} onClick={onClick}>
        {label}
      </button>
    ),
    StatusPanel: ({ detail }: { detail?: string }) => <p>{detail}</p>,
  }
  return new Proxy(known, {
    has: () => true,
    get: (_, name) => (name === 'then' ? undefined : (Reflect.get(known, name) ?? Plain)),
  })
})

const { TailscalePage } = await import('./index')
const called: string[] = []
/** What the worker answers. The rest never comes: which section is open doesn't wait for it. */
let answers: Record<string, Promise<unknown>>
const host = {
  iii: {
    call: (fn: string) => {
      called.push(fn)
      return answers[fn] ?? new Promise(() => {})
    },
  },
}
let root: Root

async function open(paneId = 'one') {
  const props = { host, paneId, tabId: 'tab', panelSide: 'left' } as never
  root = createRoot(document.body.appendChild(document.createElement('div')))
  await act(async () => root.render(<TailscalePage {...(props as Parameters<typeof TailscalePage>[0])} />))
}
async function close() {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  called.length = 0
}
const items = () => [...document.querySelectorAll<HTMLElement>('[data-selected]')]
const pick = (label: string) =>
  act(async () =>
    items()
      .find((item) => item.textContent === label)
      ?.click(),
  )
const selected = () => items().find((item) => item.dataset.selected === 'true')?.textContent

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  answers = {}
})
afterEach(async () => {
  await close()
  vi.unstubAllGlobals()
})

it('opens the section it was left on, and loads it', async () => {
  await open()
  expect(selected()).toBe('Overview')
  await pick('Devices')
  await close()
  await open()
  expect(selected()).toBe('Devices')
  expect(called).toContain('tailscale::peers::list')
})

it('is each pane’s own', async () => {
  await open()
  await pick('Settings')
  await close()
  await open('two')
  expect(selected()).toBe('Overview')
})

it.each([
  '"routes"',
  '{"section":"devices"}',
  'null',
  'devices',
])('opens on Overview when the browser holds %s', async (kept) => {
  window.localStorage.setItem('tailscale:one:section', kept)
  await open()
  expect(selected()).toBe('Overview')
})

it('still says why its section did not load when the status comes after that', async () => {
  let arrive = (_: object) => {}
  answers = {
    'tailscale::status': new Promise((done) => {
      arrive = done
    }),
    'tailscale::configuration': Promise.resolve({ allow_funnel: false, default_https_port: 443, console_url: '' }),
    'tailscale::peers::list': Promise.reject(new Error('no peers today')),
  }
  window.localStorage.setItem('tailscale:one:section', '"devices"')
  await open()
  expect(document.body.textContent).toContain('no peers today')
  await act(async () => arrive({ installed: true, online: true, tailscale_ips: [], health: [], routes: [] }))
  expect(document.body.textContent).toContain('no peers today')
})

it('loads Network also after Files has read the DNS status', async () => {
  answers = {
    'tailscale::file::targets': Promise.resolve({ targets: [] }),
    'tailscale::dns::status': Promise.resolve({
      magic_dns: true,
      resolvers: [],
      search_domains: [],
      split_dns_routes: [],
      cert_domains: [],
    }),
  }
  window.localStorage.setItem('tailscale:one:section', '"files"')
  await open()
  await pick('Network')
  expect(called).toContain('tailscale::exit-node::list')
})
