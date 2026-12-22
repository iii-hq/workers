// Alert1 and Phone-Alert of the canvas: the overlay iii cloud draws over any screen. Read once, then pushed; the
// desktop stack (3 at most), the phone's band, Open and Review (open the page and dismiss), the ×.
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { AlertOverlay, routeOf } from '../AlertOverlay'
import { alerts, crashloop } from '../fixtures/alerts'
import { type Board, boards } from '../fixtures/index'
import type { CloudAlert } from '../types'
import { fakeHost } from './host'

let el: HTMLDivElement
let root: Root
let phone = false
/** What the browser keeps: which alerts it has shown. */
const kept = new Map<string, string>()
beforeEach(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true })
  phone = false
  kept.clear()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => kept.get(k) ?? null,
    setItem: (k: string, v: string) => void kept.set(k, v),
  })
  window.matchMedia = ((q: string) => ({
    matches: phone && q.includes('639'),
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  })) as unknown as typeof window.matchMedia
  el = document.createElement('div')
  document.body.append(el)
  root = createRoot(el)
})
afterEach(() => {
  act(() => root.unmount())
  el.remove()
  vi.unstubAllGlobals()
})

const flush = () => act(async () => void (await new Promise((r) => setTimeout(r, 0))))
const status = (boards as Record<string, Board>)['alerts-overlay'].status

function mount(list: CloudAlert[] = alerts, onCall: Record<string, unknown> = {}) {
  const h = fakeHost(status, { 'iii-cloud::alerts': { alerts: list }, ...onCall })
  act(() => root.render(<AlertOverlay host={h.host} />))
  return h
}
const button = (t: string) =>
  [...el.querySelectorAll('button')].find((b) => b.textContent?.trim() === t || b.getAttribute('aria-label') === t)
/** The Open / Review button of every card drawn. */
const opens = () => [...el.querySelectorAll('.iii-cloud-alert-actions > button:first-child')]
const click = (n: Element | null | undefined) => act(async () => void (n as HTMLElement).click())
/** What the worker's `on-change` of kind alerts reaches the page as. */
const push = (h: ReturnType<typeof fakeHost>, list: CloudAlert[]) =>
  act(() =>
    h.handlers.get('iii::iii-cloud-ui::alerts::console-test')?.({
      kind: 'alerts',
      id: 'current',
      record: { alerts: list },
    }),
  )

describe('the alerts overlay', () => {
  it('draws nothing without alerts, and observes only the alerts of on-change', async () => {
    const h = mount([])
    await flush()
    expect(el.innerHTML).toBe('')
    expect(h.observed[0].source).toEqual({
      function_id: 'iii-cloud::on-change',
      filters: { 'input.kind': { $eq: 'alerts' } },
    })
    // It reads nothing else on mount: no status, no timer.
    expect(h.calls.map((c) => c.id)).toEqual(['iii-cloud::alerts'])
  })

  it('draws one card, the most important alert, with Open, Ask your agent and what is left (b09)', async () => {
    mount()
    await flush()
    const text = el.textContent ?? ''
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(1)
    expect(text).toContain('2 more')
    expect(text).toContain('Esc dismiss')
    expect([...el.querySelectorAll('.iii-cloud-alert button:not([aria-label])')].map((b) => b.textContent)).toEqual([
      'Open',
      'Ask your agent',
    ])
    expect(el.querySelectorAll('[aria-label="Dismiss"]')).toHaveLength(1)
    await click(button('2 more'))
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(3)
    expect(el.textContent).toContain('Show less')
    const all = el.textContent ?? ''
    expect(all).toContain('registry · dev · now')
    expect(all).toContain('#20 failed at Build')
    expect(all).toContain('Pulling rust:1.91 timed out after 10 min. dev still serves #17.')
    expect(all).toContain('registry · production · 2m ago')
    expect(all).toContain("production's engine is restarting")
    expect(opens().map((b) => b.textContent)).toEqual(['Open', 'Review', 'Open'])
    expect(el.querySelectorAll('[aria-label="Dismiss"]')).toHaveLength(3)
  })

  it('shows one card and counts the rest', async () => {
    const more = { ...alerts[0], id: 'failed:dep-30', title: '#30 failed at Build' }
    mount([more, ...alerts])
    await flush()
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(1)
    // Ranked like the phone: the failures first, and the rest is counted.
    expect(button('3 more')).toBeDefined()
    await click(button('3 more'))
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(4)
  })

  it('ranks the desktop stack by importance, not by arrival', async () => {
    mount([alerts[2], alerts[1], alerts[0], { ...crashloop, id: 'crash:2' }, { ...alerts[2], id: 'engine:2' }])
    await flush()
    await click(button('4 more'))
    const titles = [...el.querySelectorAll('.iii-cloud-alert-title')].map((t) => t.textContent)
    expect(titles.slice(0, 3)).toEqual([
      '#20 failed at Build',
      'api keeps restarting on dev',
      '#22 waits for your action',
    ])
  })

  it('has no count for one alert: its × is enough', async () => {
    mount([alerts[0]])
    await flush()
    expect(el.textContent).not.toContain('more')
    expect(button('Dismiss all')).toBeUndefined()
  })

  it('Ask your agent hands the alert to the chat as a draft, and Esc dismisses the card on top', async () => {
    const h = mount()
    await flush()
    await click(button('Ask your agent'))
    expect(h.compose).toHaveBeenCalledWith({
      text: expect.stringContaining(`${alerts[0].title} (${alerts[0].project} · ${alerts[0].environment}).`),
    })
    await act(
      async () => void document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })),
    )
    expect(h.calls.filter((c) => c.id === 'iii-cloud::alerts::dismiss').map((c) => c.payload)).toEqual([
      { id: 'failed:dep-20' },
    ])
  })

  it('never offers Esc for an approval, and Esc leaves it', async () => {
    const h = mount([alerts[1]])
    await flush()
    expect(el.textContent).not.toContain('Esc dismiss')
    await act(
      async () => void document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })),
    )
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss')).toBe(false)
  })

  it('the × asks the worker, and the push of the book is what redraws', async () => {
    const h = mount([alerts[0], alerts[2]])
    await flush()
    await click(button('1 more'))
    expect(button('Dismiss all')).toBeUndefined()
    await click(el.querySelectorAll('[aria-label="Dismiss"]')[1])
    expect(h.calls.at(-1)).toEqual({ id: 'iii-cloud::alerts::dismiss', payload: { id: alerts[2].id } })
    await push(h, [alerts[2]])
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(1)
    await push(h, [])
    expect(el.innerHTML).toBe('')
  })

  it('Open dismisses what it opens, Review keeps the approval; the × only dismisses', async () => {
    const h = mount()
    await flush()
    await click(button('Open'))
    expect(h.open).toHaveBeenLastCalledWith({
      pageId: 'iii-cloud',
      context: { at: 'env', env: alerts[0].environment_id, deploy: 'dep-20' },
    })
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss' && c.payload?.id === 'failed:dep-20')).toBe(true)
    h.calls.length = 0
    await click(button('2 more'))
    await click(button('Review'))
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss')).toBe(false)
    expect(h.open).toHaveBeenLastCalledWith({
      pageId: 'iii-cloud',
      context: { at: 'deploy', env: alerts[1].environment_id, deploy: 'dep-22', review: true },
    })
    expect(routeOf(alerts[2])).toEqual({ at: 'env', env: alerts[2].environment_id })
    // The ×: no page. (The card folded when the review opened under it.)
    await click(el.querySelector('.iii-cloud-alerttab'))
    h.open.mockClear()
    await click(el.querySelectorAll('[aria-label="Dismiss"]')[2])
    expect(h.open).not.toHaveBeenCalled()
  })

  it('Open is off, with a spinner, while it opens, and dismisses only after the page was opened (GP-09)', async () => {
    let release: (s: unknown) => void = () => undefined
    const slow = new Promise((r) => {
      release = r
    })
    const h = fakeHost((() => slow) as unknown as typeof status, { 'iii-cloud::alerts': { alerts } })
    act(() => root.render(<AlertOverlay host={h.host} />))
    await flush()
    const open = button('Open') as HTMLButtonElement
    await click(open)
    expect(open.disabled).toBe(true)
    expect(open.querySelector('[role=progressbar], .iii-cloud-spinner, svg')).toBeTruthy()
    expect(h.open).not.toHaveBeenCalled()
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss')).toBe(false)
    await act(async () => release(status))
    await flush()
    expect(h.open).toHaveBeenCalledTimes(1)
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss' && c.payload?.id === 'failed:dep-20')).toBe(true)
    expect((button('Open') as HTMLButtonElement).disabled).toBe(false)
  })

  it("keeps the alert when the other project's switch fails, and says a dismiss that failed", async () => {
    const recent = {
      path: '/work/activity-report',
      repository: 'acme/activity-report',
      cloud_project_id: 'proj-activity-report',
      cloud_project_name: 'activity-report',
      mode: 'worktree',
      used_at: T,
    }
    const h = fakeHost({ ...status, recent_projects: [recent] } as typeof status, {
      'iii-cloud::alerts': { alerts },
      'iii-cloud::project::use': new Error('no'),
      'iii-cloud::alerts::dismiss': new Error('no'),
    })
    act(() => root.render(<AlertOverlay host={h.host} />))
    await flush()
    await click(button('2 more'))
    await click(opens()[2])
    expect(h.open).toHaveBeenCalled()
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss')).toBe(false)
    await click(el.querySelectorAll('[aria-label="Dismiss"]')[0])
    expect(el.textContent).toContain("Couldn't dismiss that. Try again.")
  })

  it('redraws the age of an alert as the minutes pass (GP-15)', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] })
    try {
      vi.setSystemTime(Date.parse(alerts[0].at) + 60_000)
      mount()
      await flush()
      const before = el.textContent
      expect(before).toContain('1m ago')
      await act(async () => void vi.advanceTimersByTime(120_000))
      expect(el.textContent).toContain('3m ago')
    } finally {
      vi.useRealTimers()
    }
  })

  it("takes up another project's environment before it opens the page", async () => {
    const recent = {
      path: '/work/activity-report',
      repository: 'acme/activity-report',
      cloud_project_id: 'proj-activity-report',
      cloud_project_name: 'activity-report',
      mode: 'worktree',
      used_at: T,
    }
    const h = fakeHost({ ...status, recent_projects: [recent] } as typeof status, { 'iii-cloud::alerts': { alerts } })
    act(() => root.render(<AlertOverlay host={h.host} />))
    await flush()
    await click(button('2 more'))
    await click(opens()[2])
    const used = h.calls.find((c) => c.id === 'iii-cloud::project::use')
    expect(used?.payload).toEqual({
      path: '/work/activity-report',
      cloud_project_id: 'proj-activity-report',
      environment_id: alerts[2].environment_id,
      mode: 'worktree',
    })
    expect(h.open).toHaveBeenCalled()
  })

  it('on a phone is one band with the most important alert, Open, "2 more" and ×', async () => {
    phone = true
    // The restart arrived last, but the failure is the one to show.
    mount([alerts[2], alerts[1], alerts[0]])
    await flush()
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(1)
    expect(el.querySelector('.iii-cloud-alerts')?.hasAttribute('data-phone')).toBe(true)
    expect(el.textContent).toContain('#20 failed at Build')
    expect(button('Dismiss all')).toBeUndefined()
    expect(button('Open')).toBeDefined()
    await click(button('2 more'))
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(3)
    expect(button('Show less')).toBeDefined()
    await click(button('Show less'))
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(1)
    await click(button('Dismiss'))
    const h = mount([alerts[0]])
    await flush()
    expect(button('2 more')).toBeUndefined()
    expect(h.calls.length).toBeGreaterThan(0)
  })
})

describe('an outage that lasts (D-96)', () => {
  const card = () => el.querySelector('.iii-cloud-alerts')
  const tab = () => el.querySelector('.iii-cloud-alerttab')
  const pass = (ms: number) => act(async () => void vi.advanceTimersByTime(ms))
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
  })
  afterEach(() => void vi.useRealTimers())
  // The timers are faked: the read settles in microtasks alone.
  const settle = () => act(async () => void (await Promise.resolve()))

  it.each([
    false,
    true,
  ])('is said once, then folds by itself and leaves the screen to the chat (phone: %s)', async (p) => {
    phone = p
    const h = mount([crashloop])
    await settle()
    expect(card()?.textContent).toContain('api keeps restarting on dev')
    await pass(10_000)
    expect(card()).toBeNull()
    expect(tab()?.getAttribute('aria-label')).toBe('Show api keeps restarting on dev')
    // Folded is not dismissed: the outage goes on, and one press brings it back until the person hides it.
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss')).toBe(false)
    await click(tab())
    await pass(60_000)
    expect(card()?.textContent).toContain('api keeps restarting on dev')
    expect(document.activeElement).toBe(card())
    await click(button('Hide'))
    expect(card()).toBeNull()
    expect(document.activeElement).toBe(tab())
  })

  it('stays while the person is on it, and Esc dismisses nothing they cannot see', async () => {
    const h = mount([crashloop])
    await settle()
    await act(async () => void card()?.dispatchEvent(new MouseEvent('pointerover', { bubbles: true })))
    await pass(60_000)
    expect(card()).not.toBeNull()
    await act(async () => void card()?.dispatchEvent(new MouseEvent('pointerout', { bubbles: true })))
    await pass(10_000)
    expect(card()).toBeNull()
    await act(
      async () => void document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true })),
    )
    expect(h.calls.some((c) => c.id === 'iii-cloud::alerts::dismiss')).toBe(false)
  })

  it('a reload does not say it again; another alert is news', async () => {
    mount([crashloop])
    await settle()
    act(() => root.render(null))
    const h = mount([crashloop])
    await settle()
    expect(card()).toBeNull()
    expect(tab()).not.toBeNull()
    await push(h, [crashloop, alerts[0]])
    expect(card()?.textContent).toContain('#20 failed at Build')
    await pass(10_000)
    expect(tab()?.getAttribute('aria-label')).toBe('Show 2 alerts from iii cloud')
    await push(h, [])
    expect(el.innerHTML).toBe('')
  })

  it('an approval folds once its page is open: the card would sit over the review', async () => {
    const h = mount([alerts[1]])
    await settle()
    await click(button('Review'))
    await settle()
    expect(h.open).toHaveBeenCalled()
    expect(card()).toBeNull()
    expect(tab()).not.toBeNull()
  })
})

describe('a worker that keeps restarting', () => {
  it('is red, opens its environment, and ranks with the failures above a wait for the person', async () => {
    mount([crashloop])
    await flush()
    expect(el.textContent).toContain('api keeps restarting on dev')
    expect(el.textContent).toContain('calls to it fail while it restarts')
    expect(button('Open')).toBeDefined()
    expect(routeOf(crashloop)).toEqual({ at: 'env', env: crashloop.environment_id })
    phone = true
    act(() => root.render(null))
    kept.clear()
    // The wait for the person came first in the list, the crash loop is still the one shown.
    mount([alerts[1], crashloop])
    await flush()
    expect(el.querySelectorAll('.iii-cloud-alert')).toHaveLength(1)
    expect(el.textContent).toContain('api keeps restarting on dev')
  })
})

const T = '2026-11-29T12:00:00Z'
