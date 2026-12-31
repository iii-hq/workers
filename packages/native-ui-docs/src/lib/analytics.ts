/**
 * What is measured here, and with what: the same as on iii.dev and its docs (iii-hq/iii, website/lib/analytics.ts and
 * website/components/site/analytics.tsx). Google Tag Manager with GA4, Common Room and PostHog, all of them only once
 * the visitor accepts, in the choice the whole of iii.dev shares.
 *
 * The playground holds a visitor's key, so nothing of this runs there: its page never calls `watchConsent`, and its
 * Content-Security-Policy would refuse the scripts. What happens there is noted (`track`) and sent by the next page of
 * the site this browser opens.
 */
const CONSENT_KEY = 'iii_cookie_consent'
const NOTES_KEY = 'iii_components_events'
const MOST = 50

const GTM_ID = 'GTM-N8DCTFB8'
const GA_ID = 'G-E4G8GW1J2Q'
const COMMON_ROOM_SITE = 'da18833a-8f00-4ad0-9833-6608b59a713a'

export type Consent = 'accepted' | 'rejected'

/** Who writes in the playground: a provider, on the visitor's key, or nobody (written in advance). */
type By = 'anthropic' | 'openai' | 'deepseek' | 'script'

/**
 * Every event, and all it says. Never what a visitor wrote, what a model answered, a key, a model's id (a tuned one has
 * its owner's name in it) or an error's text.
 */
export interface Events {
  /** Code, a page's Markdown or an app of the playground went to the clipboard, or to a file. */
  code_copied: { what: 'code' | 'page' | 'app'; how: 'copy' | 'save' }
  /** The home page's box was sent to the playground: one of its ideas, or the visitor's own words. */
  playground_asked: { idea: string }
  /** A key was tried. */
  playground_key: { by: By; works: boolean }
  playground_run: { by: By; idea: string }
  /** The first version of the app that ran. */
  playground_app: { by: By }
  /** Something was said after the first ask. */
  playground_change: { by: By }
}

type Note = { [E in keyof Events]: [E, Events[E]] }[keyof Events]

declare global {
  interface Window {
    dataLayer?: unknown[]
    gtag?: (...args: unknown[]) => void
    signals?: unknown
    posthog?: {
      capture?: (event: string, params?: object) => void
      set_config?: (config: object) => void
    }
    /** /posthog-consent.js calls it once `posthog` takes calls. */
    iiiFlushPostHog?: () => void
  }
}

/** Notes of this page that wait for an answer to the banner. They go no further than its memory. */
let undecided: Note[] = []
/** What PostHog has yet to hear: its script comes after the others. */
let late: Note[] = []
let loaded = false

export function readConsent(): Consent | null {
  try {
    const v = localStorage.getItem(CONSENT_KEY)
    return v === 'accepted' || v === 'rejected' ? v : null
  } catch {
    return null
  }
}

function kept(): Note[] {
  try {
    const notes = JSON.parse(localStorage.getItem(NOTES_KEY) ?? '[]')
    return Array.isArray(notes) ? notes : []
  } catch {
    return []
  }
}

function keep(notes: Note[]) {
  try {
    if (notes.length) localStorage.setItem(NOTES_KEY, JSON.stringify(notes.slice(-MOST)))
    else localStorage.removeItem(NOTES_KEY)
  } catch {
    // A private window: they are lost.
  }
}

function forget() {
  undecided = []
  late = []
  keep([])
}

function send([event, params]: Note) {
  window.dataLayer?.push({ event, ...params })
  // The container forwards only the events it lists to GA4, and these are not among them.
  window.gtag?.('event', event, { send_to: GA_ID, ...params })
  if (window.posthog?.capture) window.posthog.capture(event, params)
  else late.push([event, params] as Note)
}

export function track<E extends keyof Events>(event: E, params: Events[E]) {
  const note = [event, params] as unknown as Note
  const consent = readConsent()
  if (consent === 'rejected') forget()
  else if (consent === null) undecided = [...undecided, note].slice(-MOST)
  else if (loaded) send(note)
  else keep([...kept(), note])
}

function add(src: string) {
  const script = document.createElement('script')
  script.async = true
  script.src = src
  document.head.append(script)
}

function load() {
  if (!loaded) {
    loaded = true
    window.dataLayer ??= []
    window.gtag ??= function gtag() {
      // biome-ignore lint/complexity/noArguments: the tag reads an Arguments object, and skips an array
      window.dataLayer?.push(arguments)
    }
    window.dataLayer.push({ 'gtm.start': Date.now(), event: 'gtm.js' })
    add(`https://www.googletagmanager.com/gtm.js?id=${GTM_ID}`)

    if (window.signals === undefined) {
      const signals: unknown[] = []
      const call = (name: string) =>
        function queue() {
          // biome-ignore lint/complexity/noArguments: Common Room's own stub, which its script reads back
          signals.push([name, arguments])
          return signals
        }
      window.signals = Object.assign(signals, {
        _opts: { apiHost: 'https://api.cr-relay.com' },
        page: call('page'),
        identify: call('identify'),
        form: call('form'),
      })
      add(`https://cdn.cr-relay.com/v1/site/${COMMON_ROOM_SITE}/signals.js`)
    }

    window.iiiFlushPostHog = () => {
      // The site's file asks for the first page alone. Here a link opens the next one without a load.
      window.posthog?.set_config?.({ capture_pageview: 'history_change' })
      for (const [event, params] of late.splice(0)) window.posthog?.capture?.(event, params)
    }
    // The site's own file, with its project and its proxy: iii.dev serves both.
    add('/posthog-consent.js')
  }
  const notes = [...kept(), ...undecided]
  keep([])
  undecided = []
  for (const note of notes) send(note)
}

export function writeConsent(value: Consent) {
  try {
    localStorage.setItem(CONSENT_KEY, value)
  } catch {
    // It can't be remembered, so it isn't given.
    return forget()
  }
  if (value === 'accepted') load()
  else forget()
}

/** Loads what the visitor accepted, now or when they do, in this tab or in another. Says what they chose so far. */
export function watchConsent(onChange: (value: Consent | null) => void): () => void {
  const read = () => {
    const value = readConsent()
    if (value === 'accepted') load()
    else if (value === 'rejected') forget()
    onChange(value)
  }
  const onStorage = (e: StorageEvent) => {
    if (e.key === CONSENT_KEY || e.key === null) read()
  }
  // Back from the playground, the browser may bring this page as it was left: what was noted there is sent now.
  const onShow = (e: PageTransitionEvent) => {
    if (e.persisted) read()
  }
  window.addEventListener('storage', onStorage)
  window.addEventListener('pageshow', onShow)
  read()
  return () => {
    window.removeEventListener('storage', onStorage)
    window.removeEventListener('pageshow', onShow)
  }
}
