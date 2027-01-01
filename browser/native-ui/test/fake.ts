/**
 * A fake browser worker behind the test host: tabs, console, network,
 * history and Chromium state the calls read and change, and a way to hold
 * a call open (to see what the app shows while it waits).
 */

import { createTestHost, type Env, HostError, type TestHost, type TestHostOptions } from '@iii-dev/native-ui/testing'
import { beforeEach, describe, inject } from 'vitest'

type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
type Payload = Record<string, any>

export interface FakeTab {
  session_id: string
  url: string
  title?: string
  active?: boolean
  incognito?: boolean
  read_only?: boolean
  profile?: { id: string; name?: string }
  opener?: string
  handoffs?: Payload[]
  holder?: Payload | null
  asks?: number
  conversation?: Payload
  last_used_ms?: number
  wrong?: number
}

export interface Held {
  resolve(value: unknown): void
  reject(err: Error): void
  payload: Payload
}

/** A recording as the worker lists it, a whole one unless said. */
export const film = (r: Payload): Payload => ({
  state: 'ready',
  format: 'mp4',
  path: `/r/${r.recording_id}.mp4`,
  in_worker: true,
  width: 780,
  height: 1688,
  title: 'Desk lamp, brass',
  url: 'https://shop.acme.example/lamp',
  started_ms: 0,
  duration_ms: r.state === 'recording' ? 0 : 12_400,
  frames: 372,
  size_bytes: r.state === 'recording' ? 0 : 1_400_000,
  has_poster: true,
  ...r,
})

/** A part of a video as the worker gives it, 768 KiB at the most, in characters of base64. */
const CHUNK = ((768 * 1024) / 3) * 4

export class FakeBrowser {
  tabs: FakeTab[]
  next = 1
  chromium: { found: boolean; job?: Payload; supported?: boolean } = { found: true }
  consoleLog: Payload[] = []
  network: Payload[] = []
  visits: Payload[] = []
  /** What agents did, by tab, the newest first. */
  steps: Record<string, Payload[]> = {}
  /** What went wrong, by tab, the latest first; and what is behind a row, by its id. */
  wrong: Record<string, Payload[]> = {}
  details: Record<number, Payload> = {}
  /** Every recording, the newest first, each with its `moments` if any; the still of each is the same. */
  recordings: Payload[] = []
  /** Whether the machine has what makes a video. */
  ffmpeg = true
  /** The bytes of every video, in base64: as many as the `size_bytes` of one that is read, or it is another file. */
  video = 'AAAA'
  /** As much of it as one call reads, in base64. */
  chunk = CHUNK
  /** What is wherever a page is held. */
  part: Payload | null = null
  /** Where the link there goes; empty: it is none. */
  link = ''
  /** What the page itself says of it; empty: it is gone. */
  whole = { text: '', code: '' }
  /** The host it answers to, once it runs. */
  host?: TestHost
  zoom = 100
  /** The browser profiles beside the default one; null for a worker from before there were any. */
  profiles: { id: string; name: string; agents?: boolean }[] | null = []
  /** Answers by function id that win over the fake's own. */
  overrides: Record<string, (payload: Payload) => unknown> = {}
  private held = new Map<string, Held[]>()
  private holding = new Set<string>()

  constructor(tabs: FakeTab[] = []) {
    this.tabs = tabs.map((t) => ({ ...t }))
  }

  /** The next calls of `fn` wait until `release(fn)` (or their Held) answers them. */
  hold(fn: string): void {
    this.holding.add(fn)
  }

  /** The calls of `fn` held so far, oldest first. */
  waiting(fn: string): Held[] {
    return this.held.get(fn) ?? []
  }

  /** Stops holding `fn`; resolves the oldest held call with `value` (or the fake's own answer). */
  release(fn: string, value?: unknown): void {
    this.holding.delete(fn)
    const h = this.held.get(fn)?.shift()
    if (h) h.resolve(value === undefined ? this.answer(fn, h.payload) : value)
  }

  calls(): TestHostOptions['calls'] {
    const ids = [
      'sessions::list',
      'sessions::start',
      'sessions::stop',
      'profiles::list',
      'navigate',
      'history',
      'history::list',
      'console::read',
      'network::read',
      'find-in-page',
      'zoom',
      'screenshot',
      'clear-data',
      'act',
      'handoff::confirm',
      'sessions::take',
      'sessions::give_back',
      'steps::read',
      'wrong::read',
      'wrong::detail',
      'pick::resolve',
      'evaluate',
      'recording::start',
      'recording::stop',
      'recording::list',
      'recording::get',
      'recording::read',
      'recording::keep',
      'recording::delete',
      'doctor',
      'chromium::status',
      'chromium::install',
    ]
    const out: Record<string, (payload: Json) => unknown> = {}
    for (const id of ids) {
      const fn = `browser::${id}`
      out[fn] = (payload) => {
        const p = (payload ?? {}) as Payload
        if (this.holding.has(fn)) {
          return new Promise((resolve, reject) => {
            const list = this.held.get(fn) ?? []
            list.push({ resolve, reject, payload: p })
            this.held.set(fn, list)
          })
        }
        return this.answer(fn, p)
      }
    }
    return out
  }

  answer(fn: string, p: Payload): unknown {
    const override = this.overrides[fn]
    if (override) return override(p)
    const tab = this.tabs.find((t) => t.session_id === p.session_id)
    switch (fn) {
      case 'browser::sessions::list':
        return {
          sessions: this.tabs.map((t) => ({
            headless: true,
            created_ms: 0,
            last_used_ms: 0,
            console_entries: 0,
            active: true,
            ...t,
          })),
        }
      case 'browser::sessions::start': {
        const t: FakeTab = { session_id: `n${this.next++}`, url: 'about:blank', active: true, incognito: !!p.incognito }
        const profile = this.profiles?.find((known) => known.id === p.profile)
        if (profile) t.profile = profile
        this.tabs.push(t)
        return {
          ...(profile ? { profile } : {}),
          session_id: t.session_id,
          url: t.url,
          headless: true,
          read_only: false,
          incognito: !!t.incognito,
          timed_out: false,
        }
      }
      case 'browser::profiles::list':
        if (!this.profiles) throw new Error('function browser::profiles::list not found')
        return {
          profiles: [{ id: 'default', name: 'Default', default: true, agents: true }, ...this.profiles],
          limit: 24,
        }
      case 'browser::sessions::stop':
        this.tabs = this.tabs.filter((t) => t.session_id !== p.session_id)
        return { ok: true, was_running: true }
      case 'browser::navigate':
        if (tab) tab.url = p.url
        return { ok: true, url: p.url, title: 'Loaded page', timed_out: false }
      case 'browser::history':
        return { ok: true, url: tab?.url ?? '', moved: true }
      case 'browser::history::list':
        return { visits: this.visits.filter((v) => !p.query || String(v.url).includes(p.query)) }
      case 'browser::console::read':
        return this.read(this.consoleLog, p, (e) => !p.level || e.level === p.level)
      case 'browser::network::read':
        return this.read(this.network, p, (e) => !p.failed_only || e.failed)
      case 'browser::find-in-page':
        return { ok: true, count: p.query ? 3 : 0, index: p.query ? (p.action === 'next' ? 2 : 1) : 0, query: p.query }
      case 'browser::zoom': {
        const ladder = [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200]
        const i = ladder.indexOf(this.zoom)
        if (p.action === 'in') this.zoom = ladder[Math.min(i + 1, ladder.length - 1)]
        if (p.action === 'out') this.zoom = ladder[Math.max(i - 1, 0)]
        if (p.action === 'reset') this.zoom = 100
        if (p.action === 'set') this.zoom = p.level
        return { ok: true, level: this.zoom }
      }
      case 'browser::screenshot':
        return {
          content: [
            { type: 'image', mime: 'image/png', data: 'iVBORw0KGgo=' },
            { type: 'text', text: 'Screenshot of the page' },
          ],
          details: { session_id: p.session_id, url: tab?.url ?? '', width: 412, height: 800 },
        }
      case 'browser::clear-data':
        return { ok: true, cleared: ['cookies', 'cache', 'storage'] }
      case 'browser::act':
        return { ok: true, detail: '' }
      case 'browser::handoff::confirm':
        return { ok: true, handoff_id: p.handoff_id }
      case 'browser::sessions::take':
        if (!p.viewer_id) throw new HostError('invalid_input', 'missing viewer_id')
        if (tab) tab.holder = { ...tab.holder, kind: 'person', since: 5, viewer_id: p.viewer_id }
        return { ok: true, holder: tab?.holder ?? null }
      case 'browser::sessions::give_back':
        if (tab) tab.holder = null
        return { ok: true, holder: null }
      case 'browser::steps::read':
        return { steps: this.steps[p.session_id] ?? [] }
      case 'browser::wrong::read':
        return { entries: this.wrong[p.session_id] ?? [] }
      case 'browser::wrong::detail':
        return this.details[p.id] ?? { kept: false }
      case 'browser::pick::resolve': {
        // The answer is the event's: nothing is there unless a test puts it.
        const element = this.part
        if (!element) throw new HostError('invocation_failed', 'DOM.getNodeForLocation: No node found')
        void this.host?.emitObserved('browser::on-picked', { session_id: p.session_id, element, timestamp: 1 })
        return { ok: true }
      }
      case 'browser::evaluate':
        if (!p.expression.startsWith('({ secret_text: ')) return { ok: true, value: null }
        if (p.expression.includes("closest('a[href]')")) return { ok: true, value: { secret_text: this.link } }
        return { ok: true, value: { secret_text: this.whole[p.expression.includes('innerText') ? 'text' : 'code'] } }
      case 'browser::recording::start': {
        if (!this.ffmpeg) throw new HostError('invocation_failed', 'ffmpeg was not found on this machine')
        const id = `rec-${this.next++}`
        const by = p.requested_by
        this.recordings.unshift(
          film({ recording_id: id, session_id: p.session_id, state: 'recording', requested_by: by }),
        )
        void this.tell(id, 'started')
        return { ok: true, recording_id: id, path: `/r/${id}.mp4`, format: 'mp4', width: 780, height: 1688 }
      }
      case 'browser::recording::stop': {
        const running = this.recordings.find((r) => r.session_id === p.session_id && r.state === 'recording')
        if (!running) return { ok: false, duration_ms: 0, frames: 0 }
        Object.assign(running, { state: 'ready', duration_ms: 12_400, size_bytes: 1_400_000, ended_ms: 12_400 })
        void this.tell(running.recording_id, 'finished')
        return { ok: true, duration_ms: 12_400, frames: 372, recording: running }
      }
      case 'browser::recording::list':
        return { recordings: this.recordings.map(({ moments, ...r }) => r), total_bytes: 0 }
      case 'browser::recording::get': {
        // What was done in it is beside it, where the worker says so at all.
        const { moments, ...recording } = this.recorded(p.recording_id)
        return { recording, poster: 'data:image/jpeg;base64,AAAA', ...(moments && { moments }) }
      }
      case 'browser::recording::read': {
        this.recorded(p.recording_id)
        const whole = Buffer.from(this.video, 'base64')
        const at = p.offset ?? 0
        // `chunk` is how much of its base64 an answer holds.
        const most = Math.min((Math.min(this.chunk, CHUNK) / 4) * 3, p.length ?? Number.POSITIVE_INFINITY)
        return { data: whole.toString('base64', at, at + most), size: whole.length, mime: 'video/mp4' }
      }
      case 'browser::recording::keep': {
        const kept = { bucket: p.bucket ?? 'studio', key: `recordings/${p.recording_id}.mp4`, kept_ms: 5 }
        const uri = `iii://storage/${kept.bucket}/${kept.key}`
        this.recorded(p.recording_id).kept = { ...kept, uri }
        void this.tell(p.recording_id, 'kept')
        return { ok: true, ...kept, uri, size_bytes: 1 }
      }
      case 'browser::recording::delete': {
        const { in_worker } = this.recorded(p.recording_id)
        this.recordings = this.recordings.filter((r) => r.recording_id !== p.recording_id)
        void this.tell(p.recording_id, 'deleted')
        return { ok: true, video_deleted: in_worker }
      }
      case 'browser::doctor':
        return { recording_available: this.ffmpeg, issues: [] }
      case 'browser::chromium::status':
        return {
          found: this.chromium.found,
          engine: 'chromium',
          searched: [],
          install: {
            supported: this.chromium.supported ?? true,
            dir: '/cache',
            approx_download_mb: 150,
            ...(this.chromium.supported === false ? { reason: 'No build for this platform.' } : {}),
          },
          ...(this.chromium.job ? { job: this.chromium.job } : {}),
        }
      case 'browser::chromium::install':
        return { job_id: 'job1', status: 'started' }
      default:
        throw new HostError('function_not_found', `Function ${fn} not found`)
    }
  }

  private recorded(id: string): Payload {
    const r = this.recordings.find((one) => one.recording_id === id)
    if (!r) throw new HostError('invocation_failed', `no recording '${id}'; browser::recording::list names them`)
    return r
  }

  /** Says that recording `id` changed, to whoever observes that. */
  tell(id: string, change: string): Promise<number> {
    const session_id = this.recordings.find((r) => r.recording_id === id)?.session_id ?? ''
    const p = { recording_id: id, session_id, change, timestamp: 1 }
    return this.host ? this.host.emitObserved('browser::on-recording-changed', p) : Promise.resolve(0)
  }

  private read(all: Payload[], p: Payload, keep: (e: Payload) => boolean) {
    const since = p.since_seq ?? 0
    const entries = all.filter((e) => e.seq > since && keep(e)).slice(-(p.limit ?? 100))
    const last = all.reduce((m, e) => Math.max(m, e.seq), 0)
    return { entries, last_seq: last, dropped: 0 }
  }
}

/** The iii app the tests run in, unless one says another: today's. */
const running = { catalog: 9 }

/**
 * The same tests in an iii app from before the grid of tabs (the list, a title
 * bar over the page) and in one of today's: what a person can do is the same.
 */
export function eachApp(name: string, tests: (app: { grid: boolean }) => void): void {
  describe.each([1, 9])(`${name}, in an iii app of catalogue %i`, (catalog) => {
    beforeEach(() => {
      running.catalog = catalog
    })
    tests({ grid: catalog >= 8 })
  })
}

export interface Started {
  host: TestHost
  fake: FakeBrowser
}

/** A host running the app's bundle against `fake`, with the root page mounted. */
export async function start(
  options: {
    tabs?: FakeTab[]
    fake?: FakeBrowser
    env?: Partial<Env>
    ui?: TestHostOptions['ui']
    mount?: boolean
    /** The newest catalogue the iii app draws; the present one unless said. */
    catalog?: number
    storage?: TestHostOptions['storage']
    now?: number
    log?: TestHostOptions['log']
  } = {},
): Promise<Started> {
  const fake = options.fake ?? new FakeBrowser(options.tabs)
  const host = await createTestHost({
    bundle: inject('bundle'),
    ns: 'browser',
    calls: fake.calls(),
    env: options.env,
    ui: options.ui,
    catalog: options.catalog ?? running.catalog,
    ...(options.storage ? { storage: options.storage } : {}),
    ...(options.now === undefined ? {} : { now: options.now }),
    ...(options.log ? { log: options.log } : {}),
  })
  fake.host = host
  if (options.mount !== false) await host.mount('root')
  return { host, fake }
}

/** The payloads of every `call` of `fn`, in order, less that a person makes it: each says so. */
export function callsOf(host: TestHost, fn: string): Payload[] {
  return host.requests
    .filter((r) => r.method === 'call' && r.args.fn === fn)
    .map((r) => {
      const { by, ...payload } = (r.args.payload ?? {}) as Payload
      if (by !== 'person') throw new Error(`${fn} was called without saying that a person does`)
      return payload
    })
}

/** The live observers of `fn` the app holds: their args and filters. */
export function subsOf(host: TestHost, fn: string): Payload[] {
  return [...host.subscriptions.values()]
    .filter((s) => s.fn === fn)
    .map((s) => ({ args: s.args, filters: s.filters }) as Payload)
}

/** What an observer of every call of a function holds. */
export const EVERY_CALL: Payload = { args: {}, filters: {} }

/** What an observer of one tab's calls holds. */
export function tabObserver(session: string): Payload {
  return { args: {}, filters: { 'input.session_id': { $eq: session } } }
}

/** The tab list's items as the host holds them. */
export function rows(host: TestHost): Payload[] {
  return (host.find('tabs').items ?? []) as Payload[]
}

/** Whether the tabs are a grid, not a list. */
const isGrid = (host: TestHost) => host.findAll('tabs')[0]?.type !== 'List'

/** Opens tab `id` from the tabs. */
export async function openTab(host: TestHost, id: string): Promise<void> {
  if (isGrid(host)) await host.press(`open:${id}`)
  else await host.itemPress('tabs', id)
}

/** Closes tab `id` by its cross, among the tabs. */
export async function crossTab(host: TestHost, id: string): Promise<void> {
  if (isGrid(host)) await host.press(`close:${id}`)
  else await host.itemPress('tabs', id, 'tab-close')
}

/** Holds tab `id` down, among the tabs. */
export async function holdTab(host: TestHost, id: string): Promise<void> {
  if (isGrid(host)) await host.longPress(`open:${id}`)
  else await host.itemLongPress('tabs', id)
}

/** The ids of the tabs, as they are shown. */
export function ids(host: TestHost): string[] {
  if (!isGrid(host))
    return rows(host)
      .map((r) => String(r.key))
      .filter((key) => !key.startsWith('header:'))
  const tags = host.findAll({ type: 'Text' }).concat(host.findAll({ type: 'Button' }))
  const open = new Set(tags.map((n) => String(n.props?.testTag ?? '')).filter((tag) => tag.startsWith('open:')))
  // In the order of the tree: a card that waits, then the cells.
  const all: string[] = []
  const walk = (n: any) => {
    const tag = String(n?.props?.testTag ?? '')
    if (open.has(tag)) all.push(tag.slice('open:'.length))
    for (const list of Object.values(n?.slots ?? {}) as any[][]) for (const child of list ?? []) walk(child)
  }
  walk(host.find('tabs'))
  return all
}

let pending: (string | null)[] = []

/** Answers the action menus in order, each with the words of the choice; null: none. */
export function choose(...labels: (string | null)[]) {
  pending = labels
  return {
    actionMenu: (args: unknown) => {
      const label = labels.shift()
      if (!label) return -1
      const at = (args as { actions: { label: string }[] }).actions.findIndex((a) => a.label === label)
      if (at < 0) throw new Error(`no "${label}" in the menu`)
      return at
    },
  }
}

/** Answers each action menu with one choice, which may change. */
export function always(label: string | (() => string)) {
  return {
    actionMenu: (args: unknown) => {
      const wanted = typeof label === 'string' ? label : label()
      return (args as { actions: { label: string }[] }).actions.findIndex((a) => a.label === wanted)
    },
  }
}

export function exists(host: TestHost, testTag: string): boolean {
  return host.findAll(testTag).length > 0
}

/** Whether `testTag` is drawn: present and not `visible: false`. */
export function shown(host: TestHost, testTag: string): boolean {
  const all = host.findAll(testTag)
  return all.length > 0 && all.every((n) => n.props?.visible !== false)
}

export const TABS: FakeTab[] = [
  { session_id: 't1', url: 'https://example.com/', title: 'Example Domain' },
  { session_id: 't2', url: 'https://iii.dev/', title: 'iii — More application.', active: false },
  { session_id: 't3', url: 'https://github.com/login', title: 'Sign in to GitHub', incognito: true },
]

/** What a page's menu has, by its words there: what to press in the sheet that an iii app of today has for it. */
const IN_SHEET: Record<string, readonly string[]> = {
  Forward: ['more-forward'],
  Reload: ['more-reload'],
  'Find in page': ['more-find'],
  Picture: ['more-picture'],
  Record: ['more-record'],
  'Stop recording': ['more-record'],
  Recordings: ['more-recordings'],
  'What went wrong': ['more-wrong'],
  Console: ['more-wrong', 'all-console'],
  Network: ['more-wrong', 'all-network'],
  'Where this tab was': ['more-visits'],
  'Zoom in': ['zoom-in'],
  'Zoom out': ['zoom-out'],
  'Actual size': ['zoom-reset'],
  'Copy the address': ['more-copy'],
  'Share the address': ['more-share'],
  'Type into the page': ['more-type'],
  'Open in browser': ['more-outside'],
  'Forget this site…': ['more-forget'],
  'Close tab': ['more-close'],
}

export const isOpen = (host: TestHost, sheet: string): boolean => host.findAll(sheet)[0]?.props?.open === true

/** Opens the page's menu and takes `label`: in its sheet, or as the `ui` of the test does ({@link choose}). */
export async function menu(host: TestHost, label: string | null): Promise<void> {
  await host.press('tab-menu')
  if (!isOpen(host, 'more')) return
  if (pending[0] === label) pending.shift()
  if (label === null) return host.emit('more', 'dismiss')
  for (const tag of IN_SHEET[label]) {
    if (tag.startsWith('all-')) await host.select('wrong-which', 1)
    await host.press(tag)
  }
  if (isOpen(host, 'more')) await host.emit('more', 'dismiss')
}
