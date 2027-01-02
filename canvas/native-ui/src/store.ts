/**
 * What the pages share: the library and the canvas that is open, kept current
 * by the worker's event while something of the app is on screen. One VM runs
 * them all, so three widgets ask once.
 */

import {
  type Accessor,
  batch,
  createContext,
  createEffect,
  createRoot,
  createSignal,
  iii,
  type JsonObject,
  type JsonValue,
  onCleanup,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import {
  type Canvas,
  type Listing,
  type News,
  obj,
  type Pictures,
  picturesCame,
  readChange,
  readListing,
  readPictures,
  readRoundView,
  str,
} from './model/api'
import { type Kept, readKept, withHues } from './model/hues'
import { type Clock, MINUTE, SECOND } from './model/time'
import { newsTitle, why } from './model/words'

export const FN = {
  list: 'canvas::list',
  get: 'canvas::get',
  find: 'canvas::find',
  update: 'canvas::update',
  remove: 'canvas::delete',
  export: 'canvas::export',
  noteAdd: 'canvas::notes::add',
  noteEdit: 'canvas::notes::edit',
  noteRemove: 'canvas::notes::remove',
  send: 'canvas::notes::send',
  rounds: 'canvas::rounds::list',
  round: 'canvas::rounds::get',
  bringBack: 'canvas::rounds::bring-back',
  agents: 'canvas::agents',
  hand: 'canvas::hand',
  agreed: 'canvas::agreed::read',
  pictures: 'canvas::pictures',
  onChange: 'canvas::on-change',
} as const

/** Whether the calling page is on screen: not under another one. */
export const OnScreen = createContext<Accessor<boolean>>(() => true)
type Place = { apart: boolean }
/** The pages open now, the one on top last. */
const [pages, setPages] = createSignal<readonly Place[]>([])

/** The page opened last, whatever its deck: what took long is only said to who is still there. */
export const onTop = (): Place | undefined => untrack(pages)[untrack(pages).length - 1]

/**
 * In a page: whether it is the one on top. One in a deck of its own (`apart`: a tab beside a conversation) covers nothing
 * here, and nothing here covers it.
 */
export function usePlace(apart = false): Accessor<boolean> {
  const me: Place = { apart }
  setPages((all) => [...all, me])
  onCleanup(() => setPages((all) => all.filter((page) => page !== me)))
  return () =>
    apart ||
    pages()
      .filter((page) => !page.apart)
      .pop() === me
}

const [listing, setListing] = createSignal<Listing | null>(null)
const [loadError, setLoadError] = createSignal('')
const [now, setNow] = createSignal(Date.now())
const [clock, setClock] = createSignal<Clock | null>(null)

export { clock, listing, loadError, now }

export const canvas = (id: string): Canvas | undefined => listing()?.canvases.find((c) => c.id === id)

/** The person's clock, wherever it came from; none when the engine doesn't know their timezone. */
export function keepClock(sent: Clock | null): void {
  setNow(Date.now())
  // The same clock again changes nothing on screen.
  if (JSON.stringify(sent) !== JSON.stringify(untrack(clock))) setClock(sent)
}

// ── Colours ─────────────────────────────────────────────────────────────────

const HUES = 'hues'
const [hues, setHues] = createSignal<Kept>(new Map())
let huesRead: Promise<void> | null = null
/** The colours this device gave before: read before the first listing is shown, so none changes. */
function readHues(): Promise<void> {
  huesRead ??= iii.storage.get(HUES).then(
    (stored) => {
      setHues(readKept(stored))
    },
    () => undefined,
  )
  return huesRead
}

function giveHues(of: Listing): void {
  const kept = untrack(hues)
  const all = withHues(
    // The largest first, as they stand in the library: neighbours differ.
    [...of.projects].sort((a, b) => b.canvases - a.canvases).map((p) => p.name),
    kept,
  )
  if (all.size === kept.size) return
  setHues(all)
  void iii.storage.set(HUES, Object.fromEntries(all)).catch(() => undefined)
}

export { hues }
// ── Reading ─────────────────────────────────────────────────────────────────

/** Every read of this app: it says so when no answer comes. */
export const read = (fn: string, payload: JsonObject): Promise<unknown> => iii.call(fn, payload, { timeoutMs: 20_000 })

/** A timezone of this device that the engine doesn't know: then times are only told by how long ago they were. */
let refusedZone = ''

/** A read whose answer brings the person's clock. */
export async function readTimed(fn: string, payload: JsonObject): Promise<unknown> {
  const zone = iii.env.timeZone
  if (!zone || zone === refusedZone) return read(fn, payload)
  try {
    return await read(fn, { ...payload, viewer_timezone: zone })
  } catch (e) {
    if ((e as { code?: unknown }).code !== 'INVALID_TIMEZONE') throw e
    const answer = await read(fn, payload)
    refusedZone = zone
    return answer
  }
}

/** Each canvas as it was read, by its id. */
let texts: ReadonlyMap<string, string> = new Map()
/** `read`, each the very one shown before when nothing of it changed: then what shows it is left alone. What was read goes to `into`. */
function sameOnes(read: readonly Canvas[], into: Map<string, string>): Canvas[] {
  const before = new Map(untrack(listing)?.canvases.map((c) => [c.id, c]))
  return read.map((c) => {
    const text = JSON.stringify(c)
    into.set(c.id, text)
    return (texts.get(c.id) === text && before.get(c.id)) || c
  })
}

/** Canvases in one answer, and answers read for the library: past that, looking for one finds it. */
const PAGE = 200
const PAGES = 5

// Bumped on each read, so an older answer never overwrites a newer one.
let generation = 0
/** Something changed since the library was read. */
let stale = true
/** The worker's event is observed. */
let following = false
/** Goes up each time the worker is followed anew; 0 until it is, and nothing is read before that. */
const [followed, setFollowed] = createSignal(0)

export { followed }

/** Views on screen that show it: with none, it is read again when one comes back. */
let wanted = 0

export async function load(): Promise<void> {
  const mine = ++generation
  stale = false
  try {
    const [first] = await Promise.all([readTimed(FN.list, { limit: PAGE }).then(readListing), readHues()])
    // Each answer in the turn it came: a long library is never one long step.
    const seen = new Map<string, string>()
    let whole: Listing = { ...first, canvases: sameOnes(first.canvases, seen) }
    for (let page = 1; whole.cursor && page < PAGES; page++) {
      const more = readListing(await read(FN.list, { limit: PAGE, cursor: whole.cursor }))
      const known = new Set(whole.canvases.map((c) => c.id))
      // One that changed meanwhile moved to the first page: it is there twice or not at all, until the event comes.
      whole = {
        ...whole,
        canvases: [
          ...whole.canvases,
          ...sameOnes(
            more.canvases.filter((c) => !known.has(c.id)),
            seen,
          ),
        ],
        cursor: more.cursor,
      }
    }
    if (mine !== generation) return
    batch(() => {
      keepClock(first.clock)
      giveHues(whole)
      texts = seen
      setListing(whole)
      setLoadError('')
    })
  } catch (e) {
    if (mine !== generation) return
    stale = true
    setLoadError(why(e))
  }
}

/** All the canvases that `payload` asks for, as far as a library is read. */
export async function readWhole(payload: JsonObject): Promise<Listing> {
  let whole = readListing(await read(FN.list, { ...payload, limit: PAGE }))
  for (let page = 1; whole.cursor && page < PAGES; page++) {
    const more = readListing(await read(FN.list, { ...payload, limit: PAGE, cursor: whole.cursor }))
    whole = { ...whole, canvases: [...whole.canvases, ...more.canvases], cursor: more.cursor }
  }
  return whole
}

/** In a page that shows the library, or something of it. */
export function useListing(): void {
  const shown = useContext(OnScreen)
  createEffect(() => {
    if (!iii.env.visible) return
    // Until it was read once it is wanted under another page too: that one may be over nothing the person sees.
    if (!shown() && listing()) return
    // Until it is followed, following it reads it.
    wanted++
    if (following && stale) void load()
    onCleanup(() => wanted--)
  })
}

/** Who wants to hear that a canvas changed, by its id. */
const changeHandlers = new Set<(id: string, what: string) => void>()

/** While the calling scope lives, `handler` runs when `canvas::on-change` says something of `id`. */
export function onCanvas(id: string, handler: (what: string) => void): void {
  const mine = (of: string, what: string) => {
    if (of === id) handler(what)
  }
  changeHandlers.add(mine)
  onCleanup(() => changeHandlers.delete(mine))
}

/** Several changes come together while an agent draws: one reading for all of them. */
export const TOGETHER = 250

/** Follows the worker until the returned function is called. Observe first, then read: nothing falls between. */
function follow(): () => void {
  return createRoot((dispose) => {
    let soon: ReturnType<typeof setTimeout> | undefined
    let over = false
    /** Something was said of what makes the pictures: each canvas says it, and one look is enough. */
    let ofPictures = false
    stale = true
    const refresh = () => {
      if (wanted > 0 && stale) void load()
    }
    /** Observed, or connected again: what was read before this may be old. */
    const begin = () => {
      if (over) return
      following = true
      stale = true
      setFollowed((n) => n + 1)
      refresh()
    }
    const changed = iii.on(FN.onChange, {}, (payload) => {
      const change = readChange(payload)
      if (!change) return
      if (change.what === 'pictures' && !ofPictures) {
        ofPictures = true
        picturesCame()
      }
      for (const handler of [...changeHandlers]) handler(change.id, change.what)
      stale = true
      // The first of several is not kept waiting by the ones after it.
      soon ??= setTimeout(() => {
        soon = undefined
        refresh()
        if (ofPictures && untrack(pictures)) void askPictures({})
        ofPictures = false
      }, TOGETHER)
    })
    // `Today` becomes `Wed`, and nothing else here goes by itself.
    const later = setInterval(() => setNow(Date.now()), 10 * MINUTE)
    onCleanup(() => {
      over = true
      clearTimeout(soon)
      clearInterval(later)
      changed()
    })
    // A worker whose event can't be observed still answers: it is read once.
    void changed.ready.then(begin, begin)

    let wasOnline = iii.env.online
    createEffect(() => {
      const online = iii.env.online
      if (online && !wasOnline) untrack(begin)
      wasOnline = online
    })
    return dispose
  })
}

let followers = 0
let stop: (() => void) | null = null

/** In a page or a widget: follow the worker while it is on screen. */
export function useCanvases(): void {
  createEffect(() => {
    if (!iii.env.visible) return
    if (followers++ === 0) {
      setNow(Date.now())
      stop = untrack(follow)
    }
    onCleanup(() => {
      if (--followers > 0) return
      stop?.()
      stop = null
      following = false
    })
  })
}

// ── What makes the pictures ─────────────────────────────────────────────────

const [pictures, setPictures] = createSignal<Pictures | null>(null)

/** The browser that makes them, once somebody asked for it and heard; null before that. */
export { pictures }

/** Between two looks at an install. */
const LOOK = 2 * SECOND

async function askPictures(payload: JsonObject): Promise<void> {
  const before = untrack(pictures)
  try {
    const said = readPictures(await read(FN.pictures, payload))
    setPictures(said)
    // The worker says so to each canvas as well; this one is here already.
    if (said.state === 'ready' && before?.state === 'installing') setFollowed((n) => n + 1)
  } catch (e) {
    if (payload.install) setPictures({ state: 'missing', progress: null, why: why(e) })
    // One look that fails says nothing of what is known by now, from another one too: the next one is as near. While
    // nothing is, it says that there is none.
    else setPictures((now) => ({ ...(now ?? { state: 'missing', progress: null, why: null }) }))
  }
}

// ── What an agent asks ──────────────────────────────────────────────────────

const [asked, setAsked] = createSignal<ReadonlyMap<string, { at: number; words: string | null }>>(new Map())
const asking = new Set<string>()
/** Rounds looked through for it, the newest first. */
const BACK = 3

/** The library says that something is asked, the round has the words. */
async function readQuestion(c: Canvas, news: News): Promise<void> {
  const key = `${c.id} ${c.updatedAt}`
  if (asking.has(key)) return
  asking.add(key)
  try {
    let words: string | null = null
    for (let n = news.round; !words && n > 0 && n > news.round - Math.min(BACK, news.rounds); n--) {
      const round = readRoundView(await read(FN.round, { canvas_id: c.id, round: n }))
      words = round.notes.find((note) => note.state === 'asked' && note.question)?.question ?? null
    }
    setAsked((all) => new Map([...all, [c.id, { at: c.updatedAt, words }]]))
  } catch {
    // It is still said that something is asked.
  } finally {
    asking.delete(key)
  }
}

/** What is new on a canvas: the question itself, when its agent asks one. All of it: `askIn` has the part for a small place. */
export function useNews(of: Accessor<Canvas>): { title: Accessor<string>; question: Accessor<string | null> } {
  createEffect(() => {
    const c = of()
    if (c.news?.questions && untrack(asked).get(c.id)?.at !== c.updatedAt) void readQuestion(c, c.news)
  })
  const question = () => (of().news?.questions ? (asked().get(of().id)?.words ?? null) : null)
  return {
    question,
    title: () => {
      const { news } = of()
      return question() ?? (news ? newsTitle(of(), news) : '')
    },
  }
}

/** Downloads what makes them: it goes on when nobody looks. */
export const installPictures = (): Promise<void> => {
  setPictures({ state: 'installing', progress: null, why: null })
  return askPictures({ install: true })
}

/** In a view that says there are none: how far it is, for as long as it is on its way and somebody looks. */
export function usePictures(missing: Accessor<boolean>): void {
  createEffect(() => {
    if (missing()) void untrack(() => askPictures({}))
  })
  createEffect(() => {
    if (pictures()?.state !== 'installing' || !iii.env.visible) return
    const timer = setTimeout(() => void askPictures({}), LOOK)
    onCleanup(() => clearTimeout(timer))
  })
}

// ── On this device ──────────────────────────────────────────────────────────

/** What the device keeps under `key`; null when it has nothing, or doesn't answer. */
export const kept = (key: string): Promise<JsonValue | null> => iii.storage.get(key).catch(() => null)
/** False when the device has no room for it. */
export function keep(key: string, value: JsonValue | null): Promise<boolean> {
  const done = value === null ? iii.storage.remove(key) : iii.storage.set(key, value)
  return done.then(
    () => true,
    () => false,
  )
}

/** The screen the person keeps on Home. */
export interface AtHome {
  canvas: string
  board: string
  title: string
}
const HOME = 'home'
/** undefined: the device wasn't asked yet, or didn't answer yet. */
const [atHome, setAtHome] = createSignal<AtHome | null | undefined>(undefined)

export { atHome }

export function readHome(): void {
  if (untrack(atHome) !== undefined) return
  void kept(HOME).then((stored) => {
    if (untrack(atHome) !== undefined) return
    const o = obj(stored)
    const [of, board] = [str(o?.canvas), str(o?.board)]
    setAtHome(of && board ? { canvas: of, board, title: str(o?.title) ?? board } : null)
  })
}
export function keepAtHome(of: AtHome | null): void {
  setAtHome(of)
  void keep(HOME, of && { ...of })
}

/** The panel beside a drawing, put away by the person: on this device, for every canvas. */
const SIDE = 'side'
const [isPutAway, setPutAway] = createSignal<boolean | undefined>(undefined)

export { isPutAway }
export function readSide(): void {
  if (untrack(isPutAway) !== undefined) return
  void kept(SIDE).then((said) => untrack(isPutAway) === undefined && setPutAway(said === 'away'))
}
export function putAway(is: boolean): void {
  setPutAway(is)
  void keep(SIDE, is ? 'away' : null)
}

// ── What takes long ─────────────────────────────────────────────────────────

/** After this long a wait says what it is for. */
export const LONG = 5 * SECOND
const [waits, setWaits] = createSignal<readonly { words: string }[]>([])

/** What is waited for since a while, in words; the last thing asked for speaks. */
export const waitingFor = (): string => waits()[waits().length - 1]?.words ?? ''

/** While `work` goes on past `LONG`, the page on top says `words`. */
export function aloud<T>(words: string, work: Promise<T>): Promise<T> {
  const mine = { words }
  const timer = setTimeout(() => setWaits((all) => [...all, mine]), LONG)
  return work.finally(() => {
    clearTimeout(timer)
    setWaits((all) => all.filter((one) => one !== mine))
  })
}

/** Says how an action went, unless another one's toast is what matters. */
export const toast = (text: string, kind: 'success' | 'error' | 'info' = 'success'): void => iii.ui.toast(text, kind)
