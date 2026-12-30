/**
 * The app's state (design §8.5): the tab list as rows ready to draw, the
 * selected tab, and per open tab what its page shows (address, title,
 * loading, zoom, find, editing, keyboard, handoffs, errors). Frames never
 * pass through here (D5). One VM per worker, so module state is the app's.
 */

import { createList, createSignal, iii } from '@iii-dev/native-ui'
import { displayUrl, isBlank, NOT_WEB, tabTitle, webUrl } from './address'
import {
  browser,
  EVENT,
  type HistoryResult,
  type Navigated,
  type SessionInfo,
  type SessionStarted,
  type SessionStopped,
  type SessionUpdated,
  tabProfileOf,
  type WaitingHandoff,
} from './api'
import { readable } from './format'

type Signal<T> = ReturnType<typeof createSignal<T>>
export type Accessor<T> = Signal<T>[0]
export type Setter<T> = Signal<T>[1]

// ── The tab list ────────────────────────────────────────────────────────────

/** A row of the tab list. */
export interface TabRow {
  key: string
  /**
   * The List's template: 0 an awake tab, 1 a group header, 2 a sleeping tab,
   * 3 a tab that is not in the default profile, awake or asleep.
   */
  kind: 0 | 1 | 2 | 3
  title: string
  /** The address without its scheme (a tab row), or absent. */
  subtitle?: string
  icon?: string
  /** The name of the tab's profile (template 3), and whether the tab sleeps. */
  badge?: string
  selected?: boolean
}

export const tabs = createList<TabRow>({ key: 'key', kind: 'kind' })

const [sessions, setSessions] = createSignal<readonly SessionInfo[]>([])
const [selected, setSelectedId] = createSignal<string | null>(null)
const [loaded, setLoaded] = createSignal(false)
const [listError, setListError] = createSignal<string | null>(null)
const [starting, setStarting] = createSignal(false)

export { listError, loaded, selected, sessions, starting }

export const sessionOf = (id: string): SessionInfo | undefined => sessions().find((s) => s.session_id === id)

/** Regular tabs, then incognito ones, each group in the worker's order. */
export function ordered(list: readonly SessionInfo[]): SessionInfo[] {
  return [...list.filter((s) => !s.incognito), ...list.filter((s) => s.incognito)]
}

/** The rows of the list: a header per group that has tabs, then its tabs. */
export function rowsOf(list: readonly SessionInfo[], sel: string | null): TabRow[] {
  const rows: TabRow[] = []
  const group = (label: string, key: string, items: SessionInfo[]) => {
    if (!items.length) return
    rows.push({ key, kind: 1, title: label })
    for (const s of items) {
      const asleep = s.active === false
      const row: TabRow = {
        key: s.session_id,
        kind: asleep ? 2 : 0,
        title: tabTitle(s.title, s.url),
        icon: asleep ? 'moon' : s.incognito ? 'eye-off' : 'globe',
        selected: s.session_id === sel,
      }
      const sub = displayUrl(s.url)
      if (sub) row.subtitle = sub
      if (s.profile) {
        row.kind = 3
        row.badge = `${s.profile.name ?? 'Removed profile'}${asleep ? ' · asleep' : ''}`
      }
      rows.push(row)
    }
  }
  group(
    'Tabs',
    'header:tabs',
    list.filter((s) => !s.incognito),
  )
  group(
    'Incognito',
    'header:incognito',
    list.filter((s) => s.incognito),
  )
  return rows
}

/**
 * The tabs just opened, each kept in the list until a read that began after it
 * says whether it is there: its stop may have been heard before its start.
 */
const held = new Map<string, SessionInfo>()
/** Why a tab is closed that only left the list: it is not, if a later one has it. */
const MISSING = 'missing'
/** Tabs this app is closing: their `session-stopped` is no news. */
const closing = new Set<string>()
let reading = false
let readAgain = false
let refreshTimer: number | undefined
/** Counts what was heard or answered of handoffs: a read that began before
 * the last of it does not know it. */
let handoffNews = 0

/** Changes what tab `tab` waits for a person to do, on an event or an answer. */
export function heardHandoff(tab: OpenTab, next: (queue: readonly Handoff[]) => readonly Handoff[]): void {
  handoffNews++
  tab.setHandoffs(next)
}

/** Answers on their way to the worker: a read may still list what they answer. */
const answering = new Set<string>()

/** The person did what `id` asked. It shows again if the worker was not reached. */
export async function answerHandoff(tab: OpenTab, id: string): Promise<void> {
  answering.add(id)
  const asked = tab.handoffs().find((h) => h.id === id)
  heardHandoff(tab, (queue) => queue.filter((h) => h.id !== id))
  try {
    await browser.handoffDone(tab.id, id)
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
    // Without waiting for a read, which may not get through either.
    if (asked && !tab.closed()) heardHandoff(tab, (queue) => [asked, ...queue.filter((h) => h.id !== id)])
  } finally {
    answering.delete(id)
    // A read that began before the answer arrived may list it still.
    handoffNews++
    void refresh()
  }
}

/** Reads `sessions::list` now (one read at a time; a request meanwhile reads once more after). */
export async function refresh(): Promise<void> {
  if (reading) {
    readAgain = true
    return
  }
  reading = true
  try {
    const news = handoffNews
    const known = [...held.values()]
    const list = await browser.list()
    const current = news === handoffNews
    for (const tab of known) if (held.get(tab.session_id) === tab) held.delete(tab.session_id)
    applyList(list, current)
    if (!current) readAgain = true
    setListError(null)
  } catch (err) {
    setListError(readable(err))
  } finally {
    reading = false
    setLoaded(true)
    if (readAgain) {
      readAgain = false
      void refresh()
    }
  }
}

/** Every lifecycle event re-reads the list, 150 ms after the last one (design §8.4). */
export function refreshSoon(ms = 150): void {
  if (refreshTimer !== undefined) clearTimeout(refreshTimer)
  refreshTimer = setTimeout(() => {
    refreshTimer = undefined
    void refresh()
  }, ms)
}

function applyList(fresh: SessionInfo[], handoffsCurrent: boolean): void {
  for (const s of fresh) held.delete(s.session_id)
  const list = [...fresh, ...held.values()]
  const ids = new Set(list.map((s) => s.session_id))
  for (const id of [...closing]) if (!ids.has(id)) closing.delete(id)
  // The open tab left the list without the event (missed while hidden): it was
  // closed, nobody knows why, or a read that was slow does not know it yet.
  const sel = selected()
  const gone = sel && !ids.has(sel) ? openTabs.get(sel) : undefined
  const back = gone ? sessionOf(gone.id)?.opener : undefined
  if (gone && !gone.closed()) markClosed(gone, MISSING)
  for (const s of list) {
    const tab = openTabs.get(s.session_id)
    if (!tab) continue
    if (tab.closed() === MISSING) tab.setClosed(null)
    if (s.url && tab.navigating === 0) tab.setUrl(s.url)
    tab.setTitle(s.title ?? '')
    // A handoff requested before this app looked, or over since.
    if (handoffsCurrent && s.handoffs && !tab.closed())
      tab.setHandoffs(s.handoffs.filter((h) => !answering.has(h.handoff_id)).map(handoffOf))
  }
  for (const id of [...openTabs.keys()]) {
    if (ids.has(id) || id === sel) continue
    openTabs.delete(id)
    reloadAfterLoad.delete(id)
  }
  setSessions(list)
  if (back && ids.has(back)) select(back)
}

/** The tab whose page opened tab `id`, while that is there: where its end leads back to. */
function openerOf(id: string): string | undefined {
  const opener = sessionOf(id)?.opener
  return opener && sessionOf(opener) ? opener : undefined
}

/** Opens tab `id` (the detail), or closes the detail with null. */
export function select(id: string | null): void {
  if (id) {
    const info = sessionOf(id)
    const tab = openTab(id)
    tab.waking = info?.active === false
    // The tab becomes a phone the size of the view when RemoteScreen
    // resizes it; a page loaded before that keeps the desktop user agent.
    if (tab.waking || !seen.has(id)) watchMode(id)
    seen.add(id)
    if (info) {
      tab.setUrl(info.url)
      tab.setTitle(info.title ?? '')
    }
  }
  setSelectedId(id)
}

/** Ids in the order the list shows them. */
export function tabOrder(): string[] {
  return ordered(sessions()).map((s) => s.session_id)
}

/** `sessions::start`, then the new tab opens with its address field ready (design §8.4). */
export async function newTab(incognito = false, profile?: string): Promise<void> {
  if (starting()) return
  setStarting(true)
  try {
    const started = await browser.start(incognito, profile)
    if (typeof started?.session_id !== 'string' || !started.session_id) {
      throw new Error("The browser worker didn't open a tab")
    }
    const info: SessionInfo = {
      session_id: started.session_id,
      url: typeof started.url === 'string' && started.url ? started.url : 'about:blank',
      incognito: typeof started.incognito === 'boolean' ? started.incognito : incognito,
      read_only: started.read_only === true,
      active: true,
    }
    const inProfile = tabProfileOf(started.profile)
    if (inProfile) info.profile = inProfile
    held.set(info.session_id, info)
    setSessions((list) => (list.some((s) => s.session_id === info.session_id) ? list : [...list, info]))
    // A blank tab has nothing loaded with the old user agent.
    seen.add(info.session_id)
    select(info.session_id)
    openTab(info.session_id).setEditing(true)
    refreshSoon(0)
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
  } finally {
    setStarting(false)
  }
}

/**
 * `sessions::stop`; the open tab moves to the one that opened it, else to its
 * right neighbour, else the left one, else the list.
 */
export async function closeTab(id: string): Promise<void> {
  if (selected() === id) {
    const order = tabOrder()
    const i = order.indexOf(id)
    select(openerOf(id) ?? order[i + 1] ?? order[i - 1] ?? null)
  }
  closing.add(id)
  reloadAfterLoad.delete(id)
  held.delete(id)
  setSessions((list) => list.filter((s) => s.session_id !== id))
  try {
    await browser.stop(id)
  } catch (err) {
    closing.delete(id)
    iii.ui.toast(`Couldn't close the tab: ${readable(err)}`, 'error')
  } finally {
    refreshSoon(0)
  }
}

/** A lifecycle event (observed without a filter): the open tab hears its own, the list re-reads. */
export function lifecycle(fn: string, payload: SessionStarted | SessionStopped | SessionUpdated | Navigated): void {
  const id = payload.session_id
  if (typeof id !== 'string' || !id) return
  const tab = openTabs.get(id)
  if (fn === EVENT.sessionStarted) {
    started(payload as SessionStarted)
  } else if (fn === EVENT.sessionStopped) {
    const reason = (payload as SessionStopped).reason
    stopped(id, typeof reason === 'string' && reason ? reason : 'unknown')
  } else if (tab && !tab.closed()) {
    if (fn === EVENT.sessionUpdated) updated(tab, payload as SessionUpdated)
    else if (fn === EVENT.navigated) navigated(tab, (payload as Navigated).url)
  }
  refreshSoon()
}

/**
 * A site opened a window: who looks at the tab it came from goes there with it,
 * as in any browser, but not for one that the page opened on its own.
 */
function started(p: SessionStarted): void {
  const from = p.opener ? sessionOf(p.opener) : undefined
  if (!from || from.session_id !== selected() || (p.by !== 'person' && p.by !== 'agent')) return
  const info: SessionInfo = {
    session_id: p.session_id,
    url: typeof p.url === 'string' ? p.url : '',
    incognito: from.incognito,
    read_only: from.read_only,
    active: true,
    opener: from.session_id,
    ...(from.profile && { profile: from.profile }),
  }
  held.set(info.session_id, info)
  setSessions((list) => {
    if (list.some((s) => s.session_id === info.session_id)) return list
    let at = list.indexOf(from) + 1
    while (list[at]?.opener === from.session_id) at++
    return [...list.slice(0, at), info, ...list.slice(at)]
  })
  // It is a phone already, and its page must not load twice: the address of a
  // sign-in is often good for one time.
  seen.add(info.session_id)
  // The field over there keeps the focus, but nobody asks for its keyboard
  // on the way back.
  openTab(from.session_id).setKeyboard(false)
  select(info.session_id)
}

/**
 * Tab `id` stopped (closed here or elsewhere, crashed, expired, idle): its
 * row goes now, a tab just opened is no longer held for the next read, a
 * reload it waited for is dropped, and its page says why and acts no more. A
 * window of a site's leads back to the tab that opened it.
 */
function stopped(id: string, reason: string): void {
  const back = selected() === id ? openerOf(id) : undefined
  reloadAfterLoad.delete(id)
  held.delete(id)
  setSessions((list) => (list.some((s) => s.session_id === id) ? list.filter((s) => s.session_id !== id) : list))
  const tab = openTabs.get(id)
  if (tab && !closing.has(id) && !tab.closed()) markClosed(tab, reason)
  if (back) select(back)
}

/** The page of a tab that stopped: the reason, and no banner, panel, bar or wait left over. */
function markClosed(tab: OpenTab, reason: string): void {
  tab.setClosed(reason)
  tab.setHandoffs([])
  tab.setError(null)
  tab.setFind(null)
  tab.setEditing(false)
  tab.setKeyboard(false)
  if (tab.settleTimer !== undefined) clearTimeout(tab.settleTimer)
  tab.settleTimer = undefined
  tab.setLoading(false)
}

// ── The open tab ────────────────────────────────────────────────────────────

export type HistoryAction = 'back' | 'forward' | 'reload'

export interface Handoff {
  id: string
  instructions: string
  /** The words on the button that confirms. */
  label: string
}

export const handoffOf = (h: WaitingHandoff): Handoff => ({
  id: h.handoff_id,
  instructions: h.instructions ?? '',
  label: h.confirm_label || 'Continue',
})

/** What the page of an open tab shows besides the live view. */
export interface OpenTab {
  readonly id: string
  url: Accessor<string>
  setUrl: Setter<string>
  title: Accessor<string>
  setTitle: Setter<string>
  /** The indeterminate bar: a navigate in flight, or a navigation the page made (design §8.4). */
  loading: Accessor<boolean>
  setLoading: Setter<boolean>
  /** CSS zoom in percent; the worker's zoom resets on navigation, so it is applied again. */
  zoom: Accessor<number>
  setZoom: Setter<number>
  /** The find bar: null when closed. */
  find: Accessor<{ query: string; count: number; index: number } | null>
  setFind: Setter<{ query: string; count: number; index: number } | null>
  editing: Accessor<boolean>
  setEditing: Setter<boolean>
  keyboard: Accessor<boolean>
  setKeyboard: Setter<boolean>
  handoffs: Accessor<readonly Handoff[]>
  setHandoffs: Setter<readonly Handoff[]>
  /** The last navigate that did not load: the panel with Retry. */
  error: Accessor<{ url: string; detail: string } | null>
  setError: Setter<{ url: string; detail: string } | null>
  /** Why the tab stopped while open (`crashed`, `expired`, …), or null. */
  closed: Accessor<string | null>
  setClosed: Setter<string | null>
  /** The history button waiting for its answer. */
  busy: Accessor<HistoryAction | null>
  setBusy: Setter<HistoryAction | null>
  /** Opened asleep: the live view wakes it. */
  waking: boolean
  /** navigate calls of this app in flight. */
  navigating: number
  /** The 3 s fallback of a navigation the page made. */
  settleTimer?: number
}

const openTabs = new Map<string, OpenTab>()
/** Tabs this VM has opened before. */
const seen = new Set<string>()

export function openTab(id: string): OpenTab {
  let tab = openTabs.get(id)
  if (tab) return tab
  const [url, setUrl] = createSignal('')
  const [title, setTitle] = createSignal('')
  const [loading, setLoading] = createSignal(false)
  const [zoom, setZoom] = createSignal(100)
  const [find, setFind] = createSignal<{ query: string; count: number; index: number } | null>(null)
  const [editing, setEditing] = createSignal(false)
  const [keyboard, setKeyboard] = createSignal(false)
  const [handoffs, setHandoffs] = createSignal<readonly Handoff[]>((sessionOf(id)?.handoffs ?? []).map(handoffOf))
  const [error, setError] = createSignal<{ url: string; detail: string } | null>(null)
  const [closed, setClosed] = createSignal<string | null>(null)
  const [busy, setBusy] = createSignal<HistoryAction | null>(null)
  tab = {
    id,
    url,
    setUrl,
    title,
    setTitle,
    loading,
    setLoading,
    zoom,
    setZoom,
    find,
    setFind,
    editing,
    setEditing,
    keyboard,
    setKeyboard,
    handoffs,
    setHandoffs,
    error,
    setError,
    closed,
    setClosed,
    busy,
    setBusy,
    waking: false,
    navigating: 0,
  }
  openTabs.set(id, tab)
  return tab
}

/**
 * The page the app loads: the bar shows while the call is out. Every path
 * that navigates (the bar, Retry, a history pick) comes here, and only a web
 * address (http or https with a host, D10) of a tab still open goes out.
 */
export async function navigate(tab: OpenTab, address: string): Promise<void> {
  const url = webUrl(address)
  if (!url) {
    iii.ui.toast(NOT_WEB, 'error')
    return
  }
  if (tab.closed()) return
  tab.navigating++
  tab.setLoading(true)
  tab.setError(null)
  tab.setUrl(url)
  try {
    const result = await browser.navigate(tab.id, url)
    if (tab.closed()) return
    // A page that did not load keeps the address it was asked for (the tab shows Chromium's error page).
    if (result && result.ok === false) {
      const detail = typeof result.error === 'string' && result.error ? result.error : 'The page did not load.'
      tab.setError({ url, detail })
    } else {
      if (typeof result?.url === 'string' && result.url) tab.setUrl(result.url)
      if (typeof result?.title === 'string' && result.title) tab.setTitle(result.title)
    }
  } catch (err) {
    if (tab.closed()) return
    // A refusal (scheme or origin policy) throws: a toast, the address stays as it was.
    iii.ui.toast(readable(err), 'error')
    const info = sessionOf(tab.id)
    if (info) tab.setUrl(info.url)
  } finally {
    tab.navigating--
    if (tab.navigating === 0) {
      tab.setLoading(false)
      // The view turned the tab into a phone while this load was out (with
      // the desktop user agent): reload now that it settled, loaded or not.
      if (reloadAfterLoad.delete(tab.id) && openTabs.get(tab.id) === tab && !tab.closed()) reloadForMode(tab)
    }
  }
}

const NO_MOVE: Record<HistoryAction, string> = {
  back: 'No earlier page',
  forward: 'No later page',
  reload: '',
}

/** Back, forward, reload: the button waits as a spinner; nothing to move to says so. */
export async function history(tab: OpenTab, action: HistoryAction): Promise<HistoryResult | null> {
  if (tab.busy() || tab.closed()) return null
  tab.setBusy(action)
  tab.setError(null)
  try {
    const result = await browser.history(tab.id, action)
    if (tab.closed()) return null
    if (typeof result?.url === 'string' && result.url) tab.setUrl(result.url)
    if (result && !result.moved && NO_MOVE[action]) iii.ui.toast(NO_MOVE[action])
    return result
  } catch (err) {
    if (!tab.closed()) iii.ui.toast(readable(err), 'error')
    return null
  } finally {
    tab.setBusy(null)
  }
}

/** A navigation the page made (a click), not one of ours: the bar until the new title, or 3 s. */
function navigated(tab: OpenTab, url: string): void {
  if (typeof url === 'string' && url) tab.setUrl(url)
  if (tab.navigating === 0) {
    tab.setLoading(true)
    if (tab.settleTimer !== undefined) clearTimeout(tab.settleTimer)
    tab.settleTimer = setTimeout(() => settle(tab), 3000)
  }
  const level = tab.zoom()
  if (level !== 100) browser.zoom(tab.id, 'set', level).catch(() => {})
}

function updated(tab: OpenTab, p: SessionUpdated): void {
  if (typeof p.url === 'string' && p.url && tab.navigating === 0) tab.setUrl(p.url)
  if (typeof p.title === 'string') tab.setTitle(p.title)
  if (p.active === false) {
    // Asleep: it wakes as a desktop, and the live view makes it a phone again.
    tab.waking = true
    watchMode(tab.id)
  }
  if (tab.settleTimer !== undefined) settle(tab)
}

function settle(tab: OpenTab): void {
  if (tab.settleTimer !== undefined) clearTimeout(tab.settleTimer)
  tab.settleTimer = undefined
  if (tab.navigating === 0) tab.setLoading(false)
}

// ── Mobile mode (design §9.3) ───────────────────────────────────────────────

/**
 * Tabs whose next resize by the live view may switch them to the phone
 * mode, with the width of their first frame since: the new user agent only
 * reaches the page on its next load, so the app reloads such a tab once.
 */
const modeWatch = new Map<string, number | null>()

/**
 * Tabs whose mode changed while a navigate of this app was out: that page
 * was requested with the desktop user agent, so they reload once when the
 * last navigate settles (`navigate`'s finally). A Set: two changes meanwhile
 * still make one reload. Closing the tab drops the entry.
 */
const reloadAfterLoad = new Set<string>()

function watchMode(id: string): void {
  modeWatch.set(id, null)
}

/**
 * RemoteScreen's `frame` event. A host that passes the resize's
 * `mode_changed` as a third argument decides it; otherwise a watched tab
 * reloads when its frames get narrower than the first one (the desktop a
 * new or waking tab starts as, then the view's width).
 */
export function framed(tab: OpenTab, width: number, modeChanged?: unknown): void {
  if (typeof modeChanged === 'boolean') {
    modeWatch.delete(tab.id)
    if (modeChanged) reloadForMode(tab)
    return
  }
  if (!modeWatch.has(tab.id) || typeof width !== 'number') return
  const first = modeWatch.get(tab.id)
  if (first == null) modeWatch.set(tab.id, width)
  else if (width < first) {
    modeWatch.delete(tab.id)
    reloadForMode(tab)
  }
}

function reloadForMode(tab: OpenTab): void {
  if (tab.closed()) return
  if (tab.navigating > 0) {
    reloadAfterLoad.add(tab.id)
    return
  }
  // A blank page has nothing to reload: its next navigation carries the phone user agent.
  if (isBlank(tab.url())) return
  tab.setLoading(true)
  browser
    .history(tab.id, 'reload')
    .catch(() => {})
    .finally(() => {
      if (tab.navigating === 0) tab.setLoading(false)
    })
}
