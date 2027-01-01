/**
 * The app's state (design §8.5): the tabs, by id, and as rows ready to draw
 * for an app without the grid, the selected one, and per open tab what its page shows (address, title,
 * loading, zoom, find, editing, keyboard, handoffs, errors). Frames never
 * pass through here (D5). One VM per worker, so module state is the app's.
 */

import {
  batch,
  createList,
  createSignal,
  createStore,
  iii,
  type JsonObject,
  type JsonValue,
  reconcile,
  untrack,
  unwrap,
} from '@iii-dev/native-ui'
import { displayUrl, isBlank, isFault, NOT_WEB, tabTitle, webUrl } from './address'
import {
  browser,
  EVENT,
  type HistoryResult,
  holderOf,
  type Navigated,
  PICK_LATE_MS,
  type Picked,
  type Profile,
  type SessionInfo,
  type SessionStarted,
  type SessionStopped,
  type SessionUpdated,
  type Step,
  type TabProfile,
  tabProfileOf,
  type WaitingHandoff,
  waitsFor,
} from './api'
import { readable } from './format'

/** Whether this iii app draws what came with catalogue `n`. One that doesn't say is of the first. */
export const since = (n: number): boolean => (iii.env.catalog ?? 1) >= n

/** A computer: the tabs are at the left and a page's bar is over it. Else it is held in the hands. */
export const desk = (): boolean => !/^(android|ios|ipados)$/.test(iii.env.platform)

type Signal<T> = ReturnType<typeof createSignal<T>>
export type Accessor<T> = Signal<T>[0]
export type Setter<T> = Signal<T>[1]

// ── The tabs ────────────────────────────────────────────────────────────────

/** A row of the tab list (an iii app from before the grid). */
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

const same = (a: readonly string[], b: readonly string[]) => a.length === b.length && a.every((id, i) => id === b[i])

/** What is known of each tab, by its id: a field that changes redraws only what shows it. */
const [known, setKnown] = createStore<Record<string, SessionInfo>>({})
/** The tabs in the worker's order. */
const [order, setOrder] = createSignal<readonly string[]>([], { equals: same })
const [selected, setSelectedId] = createSignal<string | null>(null)
const [loaded, setLoaded] = createSignal(false)
const [listError, setListError] = createSignal<string | null>(null)
const [starting, setStarting] = createSignal(false)
/** The screen of a new tab, where nothing is open yet: its profile and incognito choice. */
const [draft, setDraft] = createSignal<{ incognito: boolean; profile?: Profile } | null>(null)

export { draft, listError, loaded, order, selected, setDraft, starting }

export const sessionOf = (id: string): SessionInfo | undefined => known[id]

/** Every tab, in the worker's order. */
export const sessions = (): SessionInfo[] => order().flatMap((id) => known[id] ?? [])

const pick = (is: (s: SessionInfo) => boolean) =>
  order().filter((id) => {
    const s = known[id]
    return s !== undefined && is(s)
  })

/** The tabs as the grid has them: who waits for a person, then the others, then the incognito ones. */
export const waiting = () => pick((s) => s.waits === true)
export const regular = () => pick((s) => s.waits !== true && !s.incognito)
export const incognito = () => pick((s) => s.waits !== true && s.incognito === true)

function setSessions(list: readonly SessionInfo[]): void {
  batch(() => {
    const ids = list.map((s) => s.session_id)
    const there = new Set(ids)
    for (const id of Object.keys(unwrap(known))) if (!there.has(id)) setKnown(id, undefined as unknown as SessionInfo)
    for (const s of list) setKnown(s.session_id, reconcile(s))
    setOrder(ids)
  })
}

/** Takes tab `id` out of what is shown. */
function drop(id: string): void {
  if (known[id]) setSessions(plain().filter((s) => s.session_id !== id))
}

/** The tabs as they are now, to read and to pass on. */
const plain = (): SessionInfo[] => untrack(order).flatMap((id) => unwrap(known)[id] ?? [])

/** Regular tabs, then incognito ones, each group in the worker's order. */
export function ordered(list: readonly SessionInfo[]): SessionInfo[] {
  return [...list.filter((s) => !s.incognito), ...list.filter((s) => s.incognito)]
}

/** The rows of the list: a header per group that has tabs, then its tabs. */
export function rowsOf(
  list: readonly SessionInfo[],
  sel: string | null,
  recorded: (id: string) => boolean = () => false,
): TabRow[] {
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
        icon: recorded(s.session_id) ? 'film' : asleep ? 'moon' : s.incognito ? 'eye-off' : 'globe',
        selected: s.session_id === sel,
      }
      const sub = [recorded(s.session_id) ? 'Recording' : '', displayUrl(s.url)].filter(Boolean).join(' · ')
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
/** A tab the person closed that Undo still brings back: as it is by now, and the tabs that stood before it. */
interface Away {
  info: SessionInfo
  before: readonly string[]
  stop: () => void
}
/** Those tabs, in the order they were closed: out of sight, and not stopped yet. */
const undoable = new Map<string, Away>()
let reading = false
let readAgain = false
let refreshTimer: number | undefined
/** Counts what was heard or answered of handoffs: a read that began before
 * the last of it does not know it. */
let handoffNews = 0
/** What an event says of a tab. */
type Heard = Partial<Pick<SessionInfo, 'url' | 'title' | 'active' | 'holder' | 'asks' | 'wrong'>>
/** Counts what was heard of the tabs, and of each tab the last word on each of these: the same, for each on its own. */
let news = 0
const heardAt = new Map<string, { [Of in keyof Heard]?: number }>()

/** An event, or an answer, says how tab `id` is now: no wait for the next read. */
function heard(id: string, now: Heard): void {
  news++
  heardAt.set(id, { ...heardAt.get(id), ...Object.fromEntries(Object.keys(now).map((of) => [of, news])) })
  const s = unwrap(known)[id]
  if (s) setKnown(id, reconcile(joined(s, now)))
  const away = undoable.get(id)
  if (away) away.info = joined(away.info, now)
  const step = now.holder?.step
  const tab = openTabs.get(id)
  // Whoever came there may have done something by now.
  if (tab && now.holder) tab.anew = false
  if (step && tab) heardSteps(tab, [step])
}

function joined(s: SessionInfo, now: Heard): SessionInfo {
  const next = { ...s, ...now }
  next.waits = waitsFor(next)
  return next
}

/** Changes what tab `tab` waits for a person to do, on an event or an answer. */
export function heardHandoff(tab: OpenTab, next: (queue: readonly Handoff[]) => readonly Handoff[]): void {
  handoffNews++
  tab.setHandoffs(next)
}

/** What was asked by `id` is over, or is being answered. */
export function handoffOver(tab: OpenTab, id: string): void {
  tab.setDone((ids) => (ids.includes(id) ? ids : [...ids, id]))
  heardHandoff(tab, (queue) => queue.filter((h) => h.id !== id))
}

/** What `tab` waits for the person to do: the queue's first, else what its holder says before the queue is there. */
export function askedOf(tab: OpenTab): Handoff | null {
  const first = tab.handoffs()[0]
  if (first) return first
  const holder = sessionOf(tab.id)?.holder
  const request = holder?.kind === 'asked' ? holder.request : undefined
  return request && !tab.done().includes(request.handoff_id) ? handoffOf(request) : null
}

/** Answers on their way to the worker: a read may still list what they answer. */
const answering = new Set<string>()

/** The person did what `id` asked. It shows again if the worker was not reached. */
export async function answerHandoff(tab: OpenTab, id: string): Promise<void> {
  answering.add(id)
  const asked = tab.handoffs().find((h) => h.id === id)
  handoffOver(tab, id)
  try {
    await browser.handoffDone(tab.id, id)
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
    tab.setDone((ids) => ids.filter((other) => other !== id))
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
    const asked = handoffNews
    const began = news
    const opened = [...held.values()]
    const list = await browser.list()
    const current = asked === handoffNews
    for (const tab of opened) if (held.get(tab.session_id) === tab) held.delete(tab.session_id)
    applyList(list, current, began)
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

function applyList(fresh: SessionInfo[], handoffsCurrent: boolean, began: number): void {
  for (const s of fresh) held.delete(s.session_id)
  const all = [...fresh, ...held.values()].map((s) => {
    // Heard after this read began: that is newer, and no more than that.
    const id = s.session_id
    const had = undoable.get(id)?.info ?? unwrap(known)[id]
    const said = Object.entries(heardAt.get(id) ?? {}).filter(([, at]) => at > began)
    return had && said.length
      ? joined(s, Object.fromEntries(said.map(([of]) => [of, had[of as keyof Heard]])) as Heard)
      : s
  })
  const ids = new Set(all.map((s) => s.session_id))
  for (const id of [...closing]) if (!ids.has(id)) closing.delete(id)
  for (const id of [...undoable.keys()]) if (!ids.has(id)) undoable.delete(id)
  for (const id of [...heardAt.keys()]) if (!ids.has(id)) heardAt.delete(id)
  // The open tab left the list without the event (missed while hidden): it was
  // closed, nobody knows why, or a read that was slow does not know it yet.
  const sel = selected()
  const gone = sel && !ids.has(sel) ? openTabs.get(sel) : undefined
  const back = gone ? sessionOf(gone.id)?.opener : undefined
  if (gone && !gone.closed()) markClosed(gone, MISSING)
  for (const s of all) {
    const away = undoable.get(s.session_id)
    if (away) away.info = s
    const tab = openTabs.get(s.session_id)
    if (!tab) continue
    if (tab.closed() === MISSING) tab.setClosed(null)
    if (s.url && tab.navigating === 0) tab.setUrl(s.url)
    tab.setTitle(s.title ?? '')
    if (s.holder) tab.anew = false
    if (s.holder?.step) heardSteps(tab, [s.holder.step])
    // A handoff requested before this app looked, or over since.
    if (handoffsCurrent && s.handoffs && !tab.closed())
      tab.setHandoffs(s.handoffs.filter((h) => !answering.has(h.handoff_id)).map(handoffOf))
  }
  for (const id of [...openTabs.keys()]) {
    if (ids.has(id) || id === sel) continue
    openTabs.delete(id)
    reloadAfterLoad.delete(id)
  }
  setSessions(all.filter((s) => !undoable.has(s.session_id)))
  if (back && ids.has(back)) show(back)
}

/** The tab whose page opened tab `id`, while that is there: where its end leads back to. */
function openerOf(id: string): string | undefined {
  const opener = sessionOf(id)?.opener
  return opener && sessionOf(opener) ? opener : undefined
}

/** Opens tab `id` (the detail), or closes the detail with null: the person's choice, in place of a new tab's screen. */
export function select(id: string | null): void {
  batch(() => {
    setDraft(null)
    show(id)
  })
}

/** The same where nobody picked it: a new tab's screen stays over it, with what is typed there. */
function show(id: string | null): void {
  batch(() => {
    if (id) {
      const info = sessionOf(id)
      const tab = openTab(id)
      tab.setWaking(info?.active === false)
      if (info?.active === false) {
        tab.lastUsed = info.last_used_ms
        tab.anew = !info.holder
      }
      // The tab becomes a phone the size of the view when RemoteScreen
      // resizes it; a page loaded before that keeps the desktop user agent.
      if (tab.waking() || !seen.has(id)) watchMode(id)
      seen.add(id)
      if (info) {
        tab.setUrl(info.url)
        tab.setTitle(info.title ?? '')
      }
    }
    setSelectedId(id)
  })
}

/** Ids in the order the screen shows them. */
export function tabOrder(): string[] {
  return ordered(sessions()).map((s) => s.session_id)
}

/** Counts the pages opened and left: nobody says which one is on top. */
let moves = 0

/** Opens page `name`; what it was left with, once it is. */
export async function goTo<R extends JsonValue>(name: string, params?: JsonObject): Promise<R | null> {
  moves++
  try {
    return await iii.nav.push<R>(name, params)
  } finally {
    moves++
  }
}

/**
 * Says later whether the person is still where they are now: an answer that
 * comes late opens nothing over another place. It isn't told by the pages that
 * lie over the tabs, for the app may be open twice.
 */
export function stay(): () => boolean {
  const [at, tab] = [moves, selected()]
  return () => moves === at && selected() === tab && draft() === null
}

/** Counts the new tabs asked for: one that is slow to start takes the place of its own screen, not of a later one. */
let drafts = 0

/** The screen of a new tab: nothing opens in the worker before the person says where to go. */
export function openNew(incognito = false, profile?: Profile): void {
  drafts++
  setDraft({ incognito, profile })
}

/** How long a new tab waits for its size before it goes where it was sent. */
const SIZED_MS = 1500

/**
 * `sessions::start`, then the new tab opens and goes to `url`. False when
 * there is none. `from`: the tab that it is opened from, or in place of;
 * without one it takes the new tab's screen, where the person still is.
 */
export async function openAt(url: string, from?: OpenTab): Promise<boolean> {
  const source = from ?? draft()
  if (!source || starting()) return false
  const { incognito } = source
  const profile = incognito ? undefined : source.profile?.id
  setStarting(true)
  const asked = drafts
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
    if (!sessionOf(info.session_id)) setSessions([...plain(), info])
    // A blank tab has nothing loaded with the old user agent.
    seen.add(info.session_id)
    // The person may have gone elsewhere meanwhile: the tab opens, and they stay there.
    const here = from ? selected() === from.id : draft() !== null && drafts === asked
    if (here) (from ? show : select)(info.session_id)
    const tab = openTab(info.session_id)
    tab.setLoading(true)
    // The page is asked for once the tab is a phone (or this wide), so that it loads once.
    const go = () => {
      clearTimeout(timer)
      tab.sized = undefined
      void navigate(tab, url)
    }
    const timer = setTimeout(go, here ? SIZED_MS : 0)
    tab.sized = go
    refreshSoon(0)
    return true
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
    return false
  } finally {
    setStarting(false)
  }
}

/** How long a tab that was closed can come back, where nothing says that its notice went away. */
const UNDO_MS = 15_000

/** Says that something is done, with an Undo while it is said. */
function undo(text: string): Promise<boolean> {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), UNDO_MS)
    const over = (undone: boolean) => {
      clearTimeout(timer)
      resolve(undone)
    }
    iii.ui.toast(text, { action: 'Undo' }).then(over, () => over(false))
  })
}

/** `list` with a tab that was away in its place again: right after the last of those that stood before it. */
function withBack(list: SessionInfo[], away: Away): SessionInfo[] {
  const at = list.reduce((after, s, i) => (away.before.includes(s.session_id) ? i + 1 : after), 0)
  return [...list.slice(0, at), away.info, ...list.slice(at)]
}

/**
 * Closes tab `id`: the open one moves to the one that opened it, else to the
 * next one that is awake, else to the one before that is, else to the list.
 * It goes at once from what is shown, and is stopped once Undo is over.
 */
export async function closeTab(id: string): Promise<void> {
  const info = unwrap(known)[id]
  const wasOpen = selected() === id
  if (wasOpen) {
    // Nobody picked the next one: it is the one that opened this, or one that is awake.
    const all = tabOrder()
    const i = all.indexOf(id)
    const awake = [...all.slice(i + 1), ...all.slice(0, i).reverse()].find(
      (other) => sessionOf(other)?.active !== false,
    )
    show(openerOf(id) ?? awake ?? null)
  }
  if (since(3) && info) {
    // Among those that are away too, for they may come back before it.
    const row = [...undoable.values()].reduce(withBack, plain()).map((s) => s.session_id)
    const kept: Away = { info: { ...info }, before: row.slice(0, row.indexOf(id)), stop: () => {} }
    const undone = await new Promise<boolean>((resolve) => {
      kept.stop = () => resolve(false)
      undoable.set(id, kept)
      drop(id)
      void undo(`Closed ${tabTitle(info.title, info.url)}`).then(resolve)
    })
    // It stopped on its own meanwhile.
    if (!undoable.delete(id)) {
      if (undone) iii.ui.toast('That tab was closed meanwhile')
      return
    }
    if (undone) {
      if (!sessionOf(id)) setSessions(withBack(plain(), kept))
      if (wasOpen) show(id)
      refreshSoon(0)
      return
    }
  }
  closing.add(id)
  reloadAfterLoad.delete(id)
  held.delete(id)
  drop(id)
  try {
    await browser.stop(id)
  } catch (err) {
    closing.delete(id)
    iii.ui.toast(`Couldn't close the tab: ${readable(err)}`, 'error')
  } finally {
    refreshSoon(0)
  }
}

/** Nobody is there any more to undo anything: what was closed is stopped now. */
export function closeNow(): void {
  for (const { stop } of [...undoable.values()]) stop()
}

/** Takes the page for the person, or gives it back. */
export async function hold(tab: OpenTab, mine: boolean): Promise<void> {
  if (tab.taking() || tab.closed()) return
  tab.setTaking(true)
  try {
    const r = await (mine ? browser.take(tab.id) : browser.giveBack(tab.id))
    if (r && 'holder' in r) heard(tab.id, { holder: holderOf(r.holder) })
    if (r?.ok === false) iii.ui.toast(mine ? "Couldn't take the page" : "Couldn't give the page back")
  } catch (err) {
    iii.ui.toast(readable(err), 'error')
  } finally {
    tab.setTaking(false)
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
  } else if (fn === EVENT.sessionUpdated) {
    const p = payload as SessionUpdated
    const now: Heard = {}
    if (typeof p.url === 'string' && p.url) now.url = p.url
    if (typeof p.title === 'string') now.title = p.title
    if (typeof p.active === 'boolean') now.active = p.active
    if (p.holder !== undefined) now.holder = holderOf(p.holder)
    if (typeof p.asks === 'number') now.asks = p.asks
    if (typeof p.wrong === 'number') now.wrong = p.wrong
    heard(id, now)
    if (tab && !tab.closed()) updated(tab, p)
  } else if (fn === EVENT.navigated) {
    const { url } = payload as Navigated
    if (typeof url === 'string' && url) heard(id, { url })
    if (tab && !tab.closed()) navigated(tab, url)
  }
  refreshSoon()
}

/**
 * A site opened a window: who looks at the tab it came from goes there with it,
 * as in any browser, but not for one that the page opened on its own.
 */
function started(p: SessionStarted): void {
  const from = p.opener ? sessionOf(p.opener) : undefined
  if (!from || from.session_id !== selected() || draft() || (p.by !== 'person' && p.by !== 'agent')) return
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
  if (!sessionOf(info.session_id)) {
    const list = plain()
    let at = list.findIndex((s) => s.session_id === from.session_id) + 1
    while (list[at]?.opener === from.session_id) at++
    setSessions([...list.slice(0, at), info, ...list.slice(at)])
  }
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
  undoable.delete(id)
  drop(id)
  const tab = openTabs.get(id)
  if (tab && !closing.has(id) && !tab.closed()) markClosed(tab, reason)
  if (back) show(back)
}

/** The page of a tab that stopped: the reason, and no banner, panel, bar or wait left over. */
function markClosed(tab: OpenTab, reason: string): void {
  tab.setClosed(reason)
  tab.setHandoffs([])
  tab.setError(null)
  tab.setFind(null)
  tab.setEditing(false)
  tab.setKeyboard(false)
  tab.setWaking(false)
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

/** A page's place on the screen, in dp: how large a page is that fits it. */
export interface Room {
  width: number
  height: number
  /** What that goes by: with another of it, it isn't known. */
  place: string
}

/** Called as something is asked, it gives what says, once the answer is there, that no later one is already in. */
export type Order = () => () => boolean

/** For what may answer in another order than it was asked. */
export function inOrder(): Order {
  let asked = 0
  let last = 0
  return () => {
    const nth = ++asked
    return () => {
      if (nth < last) return false
      last = nth
      return true
    }
  }
}

/** What the page of an open tab shows besides the live view. */
export interface OpenTab {
  readonly id: string
  /** A closed tab can be opened again after it has left the list. */
  readonly incognito: boolean
  readonly profile?: TabProfile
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
  /** What agents did here lately, the newest first. */
  steps: Accessor<readonly Step[]>
  setSteps: Setter<readonly Step[]>
  /** The order of the reads of them, and of what is asked about the zoom. */
  stepReads: Order
  zooms: Order
  /** Opened asleep: the live view wakes it. */
  waking: Accessor<boolean>
  setWaking: Setter<boolean>
  /** *Take over* or *Give it back* waiting for its answer. */
  taking: Accessor<boolean>
  setTaking: Setter<boolean>
  /** What was asked and is over, or is being answered: the holder may still say it. */
  done: Accessor<readonly string[]>
  setDone: Setter<readonly string[]>
  /** Counts the pages it went to, also to the same address again. */
  arrivals: Accessor<number>
  setArrivals: Setter<number>
  /** The place it has, as its last picture of one as large said. */
  room: Accessor<Room | null>
  setRoom: Setter<Room | null>
  /** Whether sites see a phone in it, or a computer. */
  phone: Accessor<boolean>
  setPhone: Setter<boolean>
  /** Of one opened asleep: when it was last used, in ms. */
  lastUsed?: number
  /** Its page loads as this app wakes it, and nobody had it or came to it: nothing was done there since. */
  anew?: boolean
  /** navigate calls of this app in flight. */
  navigating: number
  /** Takes what the worker tells of the pick under way. */
  picked?: (part: Picked) => void
  /** Until it is over. */
  picking: Promise<void>
  /** A new tab that has somewhere to go: called once it has its size. */
  sized?: () => void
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
  const [steps, setSteps] = createSignal<readonly Step[]>([])
  const [waking, setWaking] = createSignal(false)
  const [taking, setTaking] = createSignal(false)
  const [done, setDone] = createSignal<readonly string[]>([])
  const [phone, setPhone] = createSignal(true)
  const [arrivals, setArrivals] = createSignal(0)
  const [room, setRoom] = createSignal<Room | null>(null)
  const info = sessionOf(id)
  tab = {
    id,
    incognito: info?.incognito === true,
    profile: info?.profile,
    url,
    // The page that didn't load keeps the address it was asked for.
    setUrl: ((next: string) => (isFault(next) ? url() : setUrl(next))) as Setter<string>,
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
    steps,
    setSteps,
    stepReads: inOrder(),
    zooms: inOrder(),
    waking,
    setWaking,
    taking,
    setTaking,
    done,
    setDone,
    arrivals,
    setArrivals,
    room,
    setRoom,
    phone,
    setPhone,
    navigating: 0,
    picking: Promise.resolve(),
  }
  openTabs.set(id, tab)
  return tab
}

/** What is at a point of its page, or null: nothing that the worker can tell. No other pick of the tab meanwhile. */
export function pickAt(tab: OpenTab, x: number, y: number): Promise<Picked | null> {
  return new Promise((resolve) => {
    let late: ReturnType<typeof setTimeout> | undefined
    const over = (part: Picked | null) => {
      if (late !== undefined) clearTimeout(late)
      tab.picked = undefined
      resolve(part)
    }
    tab.picked = over
    browser.pick(tab.id, x, y).then(
      () => {
        if (tab.picked === over) late = setTimeout(() => over(null), PICK_LATE_MS)
      },
      () => {
        if (tab.picked === over) over(null)
      },
    )
  })
}

// ── What agents do in it ────────────────────────────────────────────────────

/** As many as the worker keeps. */
const STEPS = 50
/** Steps heard, by the count of {@link news} at the time: a read that began before does not know them. */
const stepHeardAt = new WeakMap<Step, number>()

/** One an event, a list or a holder told of: of two with one id the later change is so, whichever came first. */
export function heardSteps(tab: OpenTab, steps: readonly Step[]): void {
  news++
  // Its own ones: what is stored of a tab changes in place.
  const own = steps.map((s) => ({ ...s }))
  for (const s of own) stepHeardAt.set(s, news)
  tab.setSteps((old) => mergeSteps(old, own))
}

/** Reads them: what the worker no longer has goes (it began again), and what was heard meanwhile stays. */
export async function readSteps(tab: OpenTab): Promise<void> {
  const began = news
  const isNew = tab.stepReads()
  const read = await browser.steps(tab.id)
  if (!isNew()) return
  tab.setSteps((old) =>
    mergeSteps(
      read,
      old.filter((s) => (stepHeardAt.get(s) ?? 0) > began),
    ),
  )
}

export function mergeSteps(a: readonly Step[], b: readonly Step[]): readonly Step[] {
  const byId = new Map<number, Step>()
  for (const s of [...a, ...b]) {
    const there = byId.get(s.id)
    if (!there || s.rev > there.rev) byId.set(s.id, s)
  }
  return [...byId.values()].sort((x, y) => y.id - x.id).slice(0, STEPS)
}

/** The step to show of the agent that has the page: not one of another agent's, from before. */
export function currentStep(tab: OpenTab): Step | null {
  const holder = sessionOf(tab.id)?.holder
  const newest = tab.steps()[0]
  if (holder?.kind !== 'agent' || !newest) return null
  return holder.step || newest.began >= (holder.since ?? 0) ? newest : null
}

// ── Going places ────────────────────────────────────────────────────────────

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
  tab.setArrivals((n) => n + 1)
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
  // Awake, and its picture on the way: the last one goes even if that doesn't come.
  if (p.active === true && tab.waking()) setTimeout(() => tab.setWaking(false), 3000)
  if (p.active === false) {
    // Asleep: it wakes as a desktop, and the live view makes it a phone again.
    tab.setWaking(true)
    const info = sessionOf(tab.id)
    tab.lastUsed = info?.last_used_ms
    tab.anew = !info?.holder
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
    if (tab.sized) tab.sized()
    else if (modeChanged) reloadForMode(tab)
    else tab.anew = false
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

/**
 * Whether an agent works in the page. To look at it from a phone takes nothing
 * from the agent, and to load it again would: what it wrote there. Its next
 * page is a phone's anyway. One that just woke has nothing to lose, unless an
 * agent has it, or asked for something there: that agent may have gone on
 * since, and nothing here says so in time.
 */
function agentsPage(tab: OpenTab): boolean {
  const info = sessionOf(tab.id)
  const holder = info?.holder?.kind
  return holder === 'agent' || holder === 'asked' || (info?.conversation != null && !tab.anew)
}

function reloadForMode(tab: OpenTab): void {
  if (tab.closed()) return
  if (tab.navigating > 0) {
    reloadAfterLoad.add(tab.id)
    return
  }
  // A blank page has nothing to reload: its next navigation carries the phone user agent.
  const stays = isBlank(tab.url()) || agentsPage(tab)
  // It has its size: from now on there is something to lose, also once that agent is gone.
  tab.anew = false
  if (stays) return
  tab.setLoading(true)
  browser
    .history(tab.id, 'reload')
    .catch(() => {})
    .finally(() => {
      if (tab.navigating === 0) tab.setLoading(false)
    })
}
