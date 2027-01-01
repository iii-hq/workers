// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { loadSavedEngines, pinRawStores } from '@/lib/engines'

const switchEngine = vi.fn(async () => undefined)
vi.mock('@/lib/engine-switch', () => ({
  switchEngine: (...args: unknown[]) => switchEngine(...(args as [])),
}))

import { CloudPanel } from './CloudPanel'

// biome-ignore lint/suspicious/noExplicitAny: React's act flag
;(globalThis as any).IS_REACT_ACT_ENVIRONMENT = true

let host: HTMLDivElement
let root: Root

async function settle() {
  for (let i = 0; i < 5; i++) {
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0))
    })
  }
}

function render(node: React.ReactNode) {
  host = document.createElement('div')
  document.body.appendChild(host)
  root = createRoot(host)
  act(() => root.render(node))
}

function button(name: string | RegExp): HTMLButtonElement {
  const found = [...host.querySelectorAll('button')].find((b) =>
    typeof name === 'string'
      ? b.textContent?.trim() === name
      : name.test(b.textContent ?? ''),
  )
  if (!found) throw new Error(`no button ${name}: ${host.textContent}`)
  return found
}

function click(el: HTMLElement) {
  act(() => {
    el.click()
  })
}

function type(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  act(() => {
    setter?.call(input, value)
    input.dispatchEvent(new Event('input', { bubbles: true }))
  })
}

type Route = (init?: RequestInit) => unknown
let routes: Record<string, Route> = {}
const calls: string[] = []

function json(status: number, body: unknown) {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  })
}

beforeEach(() => {
  localStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  calls.length = 0
  switchEngine.mockClear()
  vi.stubGlobal(
    'fetch',
    vi.fn(async (input: URL | string, init?: RequestInit) => {
      const url = new URL(String(input))
      const key = `${init?.method ?? 'GET'} ${url.pathname}`
      calls.push(key)
      const headers = (init?.headers ?? {}) as Record<string, string>
      expect(headers['x-iii-ade']).toBe('1')
      const route = routes[key]
      if (!route) return json(404, { code: 'NOPE', message: key })
      const out = route(init)
      return out instanceof Response ? out : json(200, out)
    }),
  )
})

afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.unstubAllGlobals()
  routes = {}
})

describe('CloudPanel', () => {
  it('signs in with a code approved at iii Cloud', async () => {
    const signedIn = false
    routes = {
      'GET /cloud/session': () =>
        signedIn
          ? { signed_in: true, user: { id: 'u', email: 'ada@example.com' } }
          : { signed_in: false },
      'POST /cloud/sign-in': () => ({
        signed_in: false,
        pending: {
          user_code: 'QWRT-7KX2',
          verification_uri: 'https://cloud.iii.dev/device',
          expires_in: 600,
        },
      }),
      'GET /cloud/teams/t1/computers': () => ({ computers: [] }),
    }
    render(<CloudPanel onDone={() => undefined} />)
    await settle()
    click(button(/Sign in to iii Cloud/))
    await settle()
    expect(host.querySelector('[data-cloud-code]')?.textContent).toBe(
      'QWRT-7KX2',
    )
    expect(host.textContent).toMatch(/cloud\.iii\.dev\/device/)
    expect(button('Open iii Cloud')).toBeTruthy()
    expect(calls).toContain('POST /cloud/sign-in')
  })

  it('opens a stopped computer by starting it, and keeps it as an engine', async () => {
    const onDone = vi.fn()
    routes = {
      'GET /cloud/session': () => ({
        signed_in: true,
        user: { id: 'u', email: 'ada@example.com', name: 'Ada' },
        teams: [{ id: 't1', name: 'Ada', personal: true }],
        team_id: 't1',
      }),
      'GET /cloud/teams/t1/computers': () => ({
        computers: [
          {
            id: 'c1',
            name: 'ada-dev',
            url: 'https://ada-dev.iii.cloud',
            engine_url: 'wss://ada-dev.iii.cloud/_iii/ws',
            state: 'stopped',
            can: { open: true, operate: true },
          },
        ],
      }),
    }
    render(<CloudPanel onDone={onDone} />)
    await settle()
    expect(host.textContent).toContain('Signed in as Ada')
    expect(host.textContent).toContain('Stopped · ada-dev.iii.cloud')
    click(button('Start and open'))
    const [saved] = loadSavedEngines()
    expect(saved).toMatchObject({
      name: 'ada-dev',
      url: 'wss://ada-dev.iii.cloud/_iii/ws',
      cloud: { team: 't1', computer: 'c1' },
    })
    expect(onDone).toHaveBeenCalled()
    expect(switchEngine).toHaveBeenCalledWith(
      expect.objectContaining({ id: saved.id, kind: 'cloud' }),
      { start: true },
    )
  })

  it('refuses a computer name the cloud would refuse', async () => {
    routes = {
      'GET /cloud/session': () => ({
        signed_in: true,
        teams: [{ id: 't1', name: 'Ada', personal: true }],
        team_id: 't1',
      }),
      'GET /cloud/teams/t1/computers': () => ({ computers: [] }),
    }
    render(<CloudPanel onDone={() => undefined} />)
    await settle()
    click(button('New computer'))
    await settle()
    const input = host.querySelector('input') as HTMLInputElement
    type(input, 'My Dev')
    click(button('Create and open'))
    await settle()
    expect(host.querySelector('[role="alert"]')?.textContent).toMatch(
      /single dashes/,
    )
    expect(calls).not.toContain('POST /cloud/teams/t1/computers')
  })

  it('creates and opens a computer from inside the Add engine form, by click and by Enter', async () => {
    // The panel lives in Add engine's <form>: a nested form there submitted
    // natively (a page reload) and the computer was never created.
    const outerSubmit = vi.fn((e: React.FormEvent) => e.preventDefault())
    let made = 0
    routes = {
      'GET /cloud/session': () => ({
        signed_in: true,
        teams: [{ id: 't1', name: 'Ada', personal: true }],
        team_id: 't1',
      }),
      'GET /cloud/teams/t1/computers': () => ({ computers: [] }),
      'POST /cloud/teams/t1/computers': (init) => {
        made++
        const body = JSON.parse(String(init?.body))
        return {
          id: `c${made}`,
          name: body.name,
          url: `https://${body.name}.iii.cloud`,
          engine_url: `wss://${body.name}.iii.cloud/_iii/ws`,
          state: 'creating',
          can: { open: true, operate: true },
        }
      },
    }
    render(
      <form onSubmit={outerSubmit}>
        <CloudPanel onDone={() => undefined} />
      </form>,
    )
    await settle()
    click(button('New computer'))
    await settle()
    expect(host.querySelectorAll('form')).toHaveLength(1)
    const input = host.querySelector('input') as HTMLInputElement
    type(input, 'ada-dev')
    click(button('Create and open'))
    await settle()
    expect(calls).toContain('POST /cloud/teams/t1/computers')
    expect(switchEngine).toHaveBeenLastCalledWith(
      expect.objectContaining({ name: 'ada-dev', kind: 'cloud' }),
      { start: true },
    )

    // The dialog closes on open in the app; here the form stays, so Enter
    // in it makes a second one.
    type(input, 'ada-two')
    act(() => {
      input.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }),
      )
    })
    await settle()
    expect(made).toBe(2)
    expect(outerSubmit).not.toHaveBeenCalled()
  })

  it('offers the sizes iii Cloud lists, a blocked one disabled with its reason', async () => {
    let sent: unknown = null
    routes = {
      'GET /cloud/session': () => ({
        signed_in: true,
        teams: [{ id: 't1', name: 'Ada', personal: true }],
        team_id: 't1',
      }),
      'GET /cloud/teams/t1/computers': () => ({ computers: [] }),
      'GET /cloud/teams/t1/computer-sizes': () => ({
        default_size: 'medium',
        sizes: [
          { size: 'small', name: 'Small', memory_gib: 2, available: true },
          { size: 'medium', name: 'Medium', memory_gib: 8, available: true },
          {
            size: 'large',
            name: 'Large',
            memory_gib: 16,
            available: false,
            unavailable: {
              code: 'PLAN_LIMIT_REACHED',
              message: 'Your plan has no large computers.',
              fix: 'Upgrade the plan.',
            },
          },
        ],
      }),
      'POST /cloud/teams/t1/computers': (init) => {
        sent = JSON.parse(String(init?.body))
        return {
          id: 'c1',
          name: 'ada-dev',
          url: 'https://ada-dev.iii.cloud',
          engine_url: 'wss://ada-dev.iii.cloud/_iii/ws',
          state: 'creating',
        }
      },
    }
    render(<CloudPanel onDone={() => undefined} />)
    await settle()
    click(button('New computer'))
    await settle()
    const tabs = [...host.querySelectorAll('[role="tab"]')]
    expect(tabs.map((t) => t.textContent)).toEqual([
      'Small2 GiB',
      'Medium8 GiB',
      'Large16 GiB',
    ])
    expect(tabs[1]?.getAttribute('aria-selected')).toBe('true')
    expect(
      tabs[2]?.hasAttribute('disabled') ||
        tabs[2]?.getAttribute('aria-disabled') === 'true' ||
        tabs[2]?.hasAttribute('data-disabled'),
    ).toBe(true)
    expect(host.textContent).toContain(
      'Large: Your plan has no large computers. Upgrade the plan.',
    )
    type(host.querySelector('input') as HTMLInputElement, 'ada-dev')
    click(button('Create and open'))
    await settle()
    expect(sent).toEqual({ name: 'ada-dev', size: 'medium' })
  })

  it('falls back to the three known sizes when iii Cloud has no list yet', async () => {
    routes = {
      'GET /cloud/session': () => ({
        signed_in: true,
        teams: [{ id: 't1', name: 'Ada', personal: true }],
        team_id: 't1',
      }),
      'GET /cloud/teams/t1/computers': () => ({ computers: [] }),
      'GET /cloud/teams/t1/computer-sizes': () =>
        json(404, { code: 'NOT_FOUND', message: 'No such API endpoint.' }),
    }
    render(<CloudPanel onDone={() => undefined} />)
    await settle()
    click(button('New computer'))
    await settle()
    expect(
      [...host.querySelectorAll('[role="tab"]')].map((t) => t.textContent),
    ).toEqual(['Small2 GiB', 'Medium4 GiB', 'Large6 GiB'])
    expect(host.querySelector('[role="alert"]')).toBeNull()
  })

  it('shows a new computer the browser could not save, and makes no second one', async () => {
    const made: Record<string, unknown>[] = []
    routes = {
      'GET /cloud/session': () => ({
        signed_in: true,
        teams: [{ id: 't1', name: 'Ada', personal: true }],
        team_id: 't1',
      }),
      'GET /cloud/teams/t1/computers': () => ({ computers: made }),
      'POST /cloud/teams/t1/computers': () => {
        made.push({
          id: 'c1',
          name: 'ada-dev',
          url: 'https://ada-dev.iii.cloud',
          engine_url: 'wss://ada-dev.iii.cloud/_iii/ws',
          state: 'creating',
        })
        return made[0]
      },
    }
    const onDone = vi.fn()
    render(<CloudPanel onDone={onDone} />)
    await settle()
    click(button('New computer'))
    await settle()
    type(host.querySelector('input') as HTMLInputElement, 'ada-dev')
    pinRawStores(
      {
        getItem: () => null,
        setItem: () => {
          throw new DOMException('full', 'QuotaExceededError')
        },
      } as unknown as Storage,
      sessionStorage,
    )
    click(button('Create and open'))
    await settle()
    expect(onDone).not.toHaveBeenCalled()
    expect(switchEngine).not.toHaveBeenCalled()
    expect(host.textContent).toContain('Not saved')
    // Once, and the list's own answer leaves the reason standing.
    expect(host.querySelectorAll('[data-cloud-computer]')).toHaveLength(1)
    expect(() => button('Create and open')).toThrow()
    pinRawStores(localStorage, sessionStorage)
    click(button('Open when ready'))
    expect(switchEngine).toHaveBeenCalledTimes(1)
    expect(
      calls.filter((c) => c === 'POST /cloud/teams/t1/computers'),
    ).toHaveLength(1)
  })
})
