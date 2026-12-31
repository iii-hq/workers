/**
 * The analytics: nothing loads or leaves before the visitor accepts, what the playground notes is sent by the next page,
 * and no event can carry what somebody wrote.
 */
import { readFileSync } from 'node:fs'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { IDEAS, ideaOf } from '@/lib/ideas'

const CONSENT = 'iii_cookie_consent'
const NOTES = 'iii_components_events'

let store: Map<string, string>
let scripts: string[]
let page: EventTarget & Record<string, any>

/** A page of the site this browser opens: a new module and a new window, over the storage that stays. */
async function open() {
  vi.resetModules()
  scripts = []
  page = Object.assign(new EventTarget(), {}) as typeof page
  vi.stubGlobal('window', page)
  vi.stubGlobal('document', {
    createElement: () => ({}),
    head: { append: (s: { src: string }) => scripts.push(s.src) },
  })
  return import('@/lib/analytics')
}

/** What /posthog-consent.js does when it loads. */
function posthog() {
  const calls: unknown[][] = []
  page.posthog = {
    capture: (...args: unknown[]) => calls.push(['capture', ...args]),
    set_config: (...args: unknown[]) => calls.push(['set_config', ...args]),
  }
  page.iiiFlushPostHog()
  return calls
}

const pushed = () => ((page.dataLayer ?? []) as any[]).map((e) => (e.event ? e : [...e]))

beforeEach(() => {
  store = new Map()
  vi.stubGlobal('localStorage', {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  })
})
afterEach(() => vi.unstubAllGlobals())

describe('consent', () => {
  it('loads nothing and stores nothing until it is given', async () => {
    const { track, watchConsent } = await open()
    const said: unknown[] = []
    watchConsent((v) => said.push(v))
    track('code_copied', { what: 'code', how: 'copy' })
    expect(said).toEqual([null])
    expect(scripts).toEqual([])
    expect(page.dataLayer).toBeUndefined()
    expect(store.size).toBe(0)
  })

  it('once given, loads the three once and sends what waited to each of them once', async () => {
    const { track, watchConsent, writeConsent } = await open()
    watchConsent(() => {})
    track('code_copied', { what: 'code', how: 'copy' })
    writeConsent('accepted')
    watchConsent(() => {})
    expect(scripts).toEqual([
      'https://www.googletagmanager.com/gtm.js?id=GTM-N8DCTFB8',
      'https://cdn.cr-relay.com/v1/site/da18833a-8f00-4ad0-9833-6608b59a713a/signals.js',
      '/posthog-consent.js',
    ])
    const ph = posthog()
    track('code_copied', { what: 'page', how: 'copy' })
    expect(pushed()).toEqual([
      { 'gtm.start': expect.any(Number), event: 'gtm.js' },
      { event: 'code_copied', what: 'code', how: 'copy' },
      ['event', 'code_copied', { send_to: 'G-E4G8GW1J2Q', what: 'code', how: 'copy' }],
      { event: 'code_copied', what: 'page', how: 'copy' },
      ['event', 'code_copied', { send_to: 'G-E4G8GW1J2Q', what: 'page', how: 'copy' }],
    ])
    expect(ph).toEqual([
      ['set_config', { capture_pageview: 'history_change' }],
      ['capture', 'code_copied', { what: 'code', how: 'copy' }],
      ['capture', 'code_copied', { what: 'page', how: 'copy' }],
    ])
  })

  it('refused, here or in another tab, drops what waited and sends nothing after', async () => {
    const { track, watchConsent, writeConsent } = await open()
    watchConsent(() => {})
    track('code_copied', { what: 'code', how: 'copy' })
    store.set(CONSENT, 'rejected')
    page.dispatchEvent(Object.assign(new Event('storage'), { key: CONSENT }))
    track('code_copied', { what: 'code', how: 'copy' })
    expect(scripts).toEqual([])
    expect(store.has(NOTES)).toBe(false)
    writeConsent('accepted')
    expect(pushed()).toHaveLength(1)
  })
})

describe('the playground', () => {
  it('loads nothing there: the next page sends what was noted, once', async () => {
    store.set(CONSENT, 'accepted')
    const playground = await open()
    playground.track('playground_run', { by: 'anthropic', idea: 'own words' })
    playground.track('playground_app', { by: 'anthropic' })
    expect(scripts).toEqual([])
    expect(page.dataLayer).toBeUndefined()

    const next = await open()
    next.watchConsent(() => {})
    const ph = posthog()
    expect(ph.slice(1)).toEqual([
      ['capture', 'playground_run', { by: 'anthropic', idea: 'own words' }],
      ['capture', 'playground_app', { by: 'anthropic' }],
    ])
    expect(store.has(NOTES)).toBe(false)
  })

  it('sends them too when the browser brings the last page back as it was', async () => {
    store.set(CONSENT, 'accepted')
    const { watchConsent } = await open()
    watchConsent(() => {})
    const ph = posthog()
    store.set(NOTES, JSON.stringify([['playground_app', { by: 'script' }]]))
    page.dispatchEvent(Object.assign(new Event('pageshow'), { persisted: true }))
    expect(ph.at(-1)).toEqual(['capture', 'playground_app', { by: 'script' }])
  })

  it('keeps no note of a visitor who has not accepted', async () => {
    for (const choice of [null, 'rejected']) {
      if (choice) store.set(CONSENT, choice)
      const { track } = await open()
      track('playground_run', { by: 'openai', idea: 'own words' })
      expect(store.has(NOTES)).toBe(false)
    }
  })

  it('has a layout without the analytics, which every other page has', () => {
    const layout = (group: string) => readFileSync(new URL(`../src/app/(${group})/layout.tsx`, import.meta.url), 'utf8')
    expect(layout('show')).toContain('<Analytics />')
    expect(layout('docs')).toContain('<Analytics />')
    expect(layout('playground')).not.toContain('<Analytics')
  })

  it('names an idea, and never repeats what somebody wrote', () => {
    expect(ideaOf(IDEAS[0]?.ask ?? '')).toBe(IDEAS[0]?.title)
    expect(ideaOf('my secret plan')).toBe('own words')
  })
})
