/**
 * The lines at hand: a few hundred of however many there are. They follow
 * the present, or stand around a moment and go on both ways as the person
 * reads. What is far behind is let go and read again on the way back.
 */

import {
  type Accessor,
  batch,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonObject,
  onCleanup,
  untrack,
} from '@iii-dev/native-ui'
import { cloud, envPath, sure } from '../store'
import { type Env, iso, obj } from './api'
import { type Filter, KEPT, told } from './logs'
import { type Hole, isTrace, join, type LogLine, readLogLine, readPage } from './logs-lines'
import { LOG } from './logs-read'
import { turn } from './turn'
import { HOUR, MINUTE, many, SECOND } from './words'

type Place = Pick<Env, 'teamId' | 'id'>
/** So many lines are at hand at most, and so many arrive in one go. */
const MOST = 600
const PAGE = 200
/** Once the engine can't stream it, the log is asked for so often. */
const POLL = 5 * SECOND
/**
 * So often it is looked whether the stream is still there, for a worker that started again has none and nobody says so;
 * and so long after it couldn't be read the log is asked for again.
 */
const CHECK = 30 * SECOND
/** Two workers are so much out of step at most. */
const STEP = 5 * SECOND
/** A line may come to iii cloud's log so late: its own stream reads that far back too. */
const LATE = 20 * SECOND
const LOST = 'Some lines may be missing here'
/** A list is at its end so long after it opened, or it isn't going there. */
const OPENING = 3 * SECOND
/** Lines that don't answer what is asked now stay so long at most, while the new ones are read. */
const STAYS = SECOND
/** What came to its end is measured for a moment more: older lines over it would move it. */
const SETTLED = SECOND / 2

const SOURCE: Record<string, string> = {
  iii: 'engine',
  'the build': 'build',
  'the setup': 'provisioning',
  'the release': 'release',
}
/** What a person asked for, as the log search takes it. */
export function queryOf(f: Filter): JsonObject {
  const q: JsonObject = {}
  if (f.problems) q.level = 'warn'
  if (f.worker !== null) q[SOURCE[f.worker] ? 'source' : 'worker'] = SOURCE[f.worker] ?? f.worker
  if (f.version) q.deployment_id = f.version
  if (f.search) q[isTrace(f.search) ? 'trace_id' : 'q'] = isTrace(f.search) ? f.search.trim().toLowerCase() : f.search
  return q
}
/** The same for a line that comes by itself. */
export function passes(l: LogLine, f: Filter): boolean {
  if (f.problems && l.level !== 'warn' && l.level !== 'error') return false
  if (f.worker !== null && l.who !== f.worker) return false
  if (f.version !== null && l.deployment !== f.version) return false
  if (!f.search) return true
  return isTrace(f.search)
    ? l.trace === f.search.trim().toLowerCase()
    : `${l.text}\n${l.body ?? ''}`.toLowerCase().includes(f.search.toLowerCase())
}

export async function page(e: Place, query: JsonObject): Promise<{ lines: LogLine[]; cursor: string | null }> {
  const raw = await cloud(`${envPath(e)}/logs`, query)
  await turn()
  return sure(readPage, raw)
}
/** The newest lines of a window, about as many as asked for, and where the older ones go on. */
export async function newest(
  e: Place,
  query: JsonObject,
  enough = PAGE,
): Promise<{ lines: LogLine[]; cursor: string | null }> {
  let lines: LogLine[] = []
  let cursor: string | null = null
  // How many a page has is iii cloud's own business.
  for (let i = 0; i < 4 && lines.length < enough; i++) {
    const next = await page(e, cursor ? { ...query, cursor } : query)
    lines = join(next.lines, lines)
    cursor = next.cursor
    if (!cursor) break
  }
  // What is drawn of them is a step of its own too.
  await turn()
  return { lines, cursor }
}

export interface Feed {
  lines: Accessor<readonly LogLine[]>
  holes: Accessor<readonly Hole[]>
  /** It follows the present; else it stands where a person reads. */
  live: Accessor<boolean>
  /** `stream`: each line as it is written; `asked`: every few seconds; null: neither now. */
  how: Accessor<'stream' | 'asked' | null>
  /** Why a line that came by itself has something hidden: the worker does so for an app whose lines others may read. */
  veiled: Accessor<string | null>
  /** Lines written since it stopped following. */
  waiting: Accessor<number>
  /**
   * Where the list stands in the present, as far as it tells: `opening` until
   * it came to its end for the first time, `away` once a person went up from
   * there. Only at the end is what is seen the newest.
   */
  stands: Accessor<'opening' | 'end' | 'away'>
  busy: Accessor<'first' | 'older' | 'newer' | null>
  error: Accessor<unknown>
  /** Which of them couldn't be read last. */
  failed: Accessor<'first' | 'older' | 'newer' | null>
  /** There is nothing older, or nothing newer yet. */
  first: Accessor<boolean>
  last: Accessor<boolean>
  /** It is read towards the present, page by page: what comes stands below, and the list stays where it is. */
  down: Accessor<boolean>
  older: () => void
  /** The list asks for what is older, as its first lines come in sight; `whole`: its last ones are in sight too. */
  start: (whole: boolean) => void
  /** Its last lines came in sight; `pressed`: the person asks for what is newer. */
  newer: (pressed?: boolean) => void
  follow: () => void
  pause: () => void
  /** To a moment; its first lines on top. */
  goTo: (at: number) => void
  /** The moment it was opened at; null: the present. */
  at: Accessor<{ at: number | null; turn: number }>
  /** How many times it began: each has a list of its own, made with its first lines in it. */
  begun: Accessor<number>
  again: () => void
}

const VEILED = 'An older iii app gets new lines with secrets as [redacted]. Update it to read them whole.'
let follows = 0

export function useFeed(
  env: Accessor<Place & Pick<Env, 'status'>>,
  filter: Accessor<Filter>,
  looking: Accessor<boolean>,
  from: number | null,
): Feed {
  const [at, setAt] = createSignal<{ at: number | null; turn: number }>({ at: from, turn: 0 })
  const [lines, setLines] = createSignal<readonly LogLine[]>([])
  const [holes, setHoles] = createSignal<readonly Hole[]>([])
  const [veiled, setVeiled] = createSignal<string | null>(null)
  const [live, setLive] = createSignal(from === null)
  const [how, setHow] = createSignal<ReturnType<Feed['how']>>(null)
  const [waiting, setWaiting] = createSignal(0)
  const [busy, setBusy] = createSignal<'first' | 'older' | 'newer' | null>('first')
  const [error, setError] = createSignal<unknown>(null)
  const [failed, setFailed] = createSignal<'first' | 'older' | 'newer' | null>(null)
  const [first, setFirst] = createSignal(false)
  const [last, setLast] = createSignal(from === null)
  const [down, setDown] = createSignal(false)
  /** Where the older ones go on, and what it was asked with. */
  let on: { cursor: string; query: JsonObject } | null = null
  const [begun, setBegun] = createSignal(0)
  /** `away`: the person went up to read, and what comes waits for them at the end. */
  const [stands, setStands] = createSignal<ReturnType<Feed['stands']>>('opening')
  const away = () => untrack(stands) === 'away'
  /** The list asked for older lines before it was at its end: it was drawn at its top, and nobody went there. */
  let early = false
  let landing: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(landing))
  /** How far the next look ahead goes: as wide as a few dozen lines were. */
  let reach = 30 * SECOND
  /** What was asked for since: an answer to an older question is let go. */
  let turn = 0

  /** Each piece of news makes the environment anew: of the log only these two are something else then. */
  const id = createMemo(() => env().id)
  const stopped = createMemo(() => env().status === 'stopped')

  const base = () => queryOf(untrack(filter))
  const since = (until: number) => iso(until - KEPT)

  /** Lines after `after`, up to where the log is now; every one of them, or a hole that says how many. */
  const ahead = async (after: number): Promise<{ lines: LogLine[]; end: boolean; hole: Hole | null }> => {
    const e = untrack(env)
    let start = after
    for (let i = 0; i < 8; i++) {
      const now = Date.now()
      const until = Math.min(start + reach, now + SECOND)
      const got = await page(e, { ...base(), since: iso(start), until: iso(until) })
      const end = until >= now
      if (got.cursor && reach > 250) {
        // More than a page in it: a narrower look, so that none is left out.
        reach /= 4
        continue
      }
      if (got.cursor)
        return {
          lines: got.lines,
          end: false,
          hole: { at: start, text: 'More lines were written in this instant than can be shown' },
        }
      if (got.lines.length < PAGE / 4) reach = Math.min(reach * 4, 24 * HOUR)
      if (got.lines.length || end) return { lines: got.lines, end, hole: null }
      start = until
    }
    return { lines: [], end: false, hole: null }
  }

  const run = async (kind: 'first' | 'older' | 'newer', act: () => Promise<void>) => {
    if (untrack(busy) && kind !== 'first') return
    const mine = kind === 'first' ? ++turn : turn
    setBusy(kind)
    setError(null)
    setFailed(null)
    try {
      await act()
    } catch (e) {
      if (mine === turn) {
        setError(e)
        setFailed(kind)
      }
    } finally {
      if (mine === turn) setBusy(null)
    }
  }
  /** Up to here no line is missing. One that is heard moves it only while `sound`: nothing fell between it and the reading. */
  let known = 0
  let sound = false
  /** Grows with each stream: what fell before it is looked for. */
  const [streams, setStreams] = createSignal(0)
  /** All since then; `whole`: it isn't too much. No end is named, for that is iii cloud's present and not the clock's here. */
  const after = async (from: number): Promise<{ lines: LogLine[]; whole: boolean }> => {
    const got = await newest(untrack(env), { ...base(), since: iso(from - STEP) }, MOST)
    return { lines: got.lines, whole: !got.cursor }
  }
  /** The newest of them, as many as a list holds. */
  const put = (next: LogLine[]) => {
    if (next.length > MOST) {
      on = null
      setFirst(false)
    }
    setLines(next.slice(-MOST))
  }
  const lost = (at: number) =>
    setHoles((all) => (all.some((h) => h.text === LOST) ? all : [...all, { at, text: LOST }]))
  const found = () => setHoles((all) => all.filter((h) => h.text !== LOST))
  /** Lines that came by themselves while older ones stand there until the log is read. */
  let came: LogLine[] | null = null
  let late: ReturnType<typeof setTimeout> | undefined
  onCleanup(() => clearTimeout(late))
  /**
   * What is there stays until the new lines are: `same` where nothing else was asked for, only nobody listened for a
   * while; `other` where something else was, and that for a moment only, for they don't answer it.
   */
  const begin = (keep: 'same' | 'other' | null = null) =>
    run('first', async () => {
      const mine = turn
      const start = untrack(at).at
      sound = false
      let old = !!keep && untrack(lines).length > 0
      const anew = () =>
        batch(() => {
          const since = came ?? []
          came = null
          old = false
          setWaiting(0)
          setDown(false)
          setLines(since)
          setHoles([])
          setVeiled(null)
          known = 0
          on = null
          early = false
          setStands('opening')
          clearTimeout(landing)
        })
      clearTimeout(late)
      came = old && start === null ? [] : null
      if (!old) anew()
      else if (keep === 'other') late = setTimeout(() => mine === turn && old && anew(), STAYS)
      /** They go on as they were. */
      const stay = () => {
        const since = came ?? []
        came = null
        arrive(since)
      }
      try {
        if (start === null) {
          const had = untrack(lines)
          // What was hidden in one of them is read whole, so it isn't known by its words again.
          if (old && keep === 'same' && known && !untrack(veiled)) {
            const more = await after(known)
            if (mine !== turn) return
            if (away()) {
              // Meanwhile the person went up to read: what is new waits for them.
              setLast(false)
              return stay()
            }
            // The list stays: who stands further up in it, which it doesn't say, keeps their place.
            if (more.whole)
              return batch(() => {
                known = more.lines[more.lines.length - 1]?.at ?? known
                setLast(true)
                found()
                put(join(join(had, more.lines), came ?? []))
                came = null
              })
          }
          const now = Date.now() + SECOND
          const query = { ...base(), since: since(now), until: iso(now) }
          const got = await newest(untrack(env), query)
          if (mine !== turn) return
          if (old && keep === 'same' && away()) {
            setLast(false)
            return stay()
          }
          batch(() => {
            if (old) anew()
            known = got.lines[got.lines.length - 1]?.at ?? now - MINUTE
            on = got.cursor ? { cursor: got.cursor, query } : null
            setFirst(!got.cursor)
            setLast(true)
            setBegun((n) => n + 1)
            // What came meanwhile is newer than what was asked for.
            setLines((had) => join(got.lines, had))
          })
          // A list that didn't get there shows older lines: they aren't said to be the newest.
          landing = setTimeout(
            () => untrack(stands) === 'opening' && untrack(lines).length && setStands('away'),
            OPENING,
          )
          return
        }
        reach = 30 * SECOND
        const got = await ahead(start)
        if (mine !== turn) return
        batch(() => {
          if (old) anew()
          setFirst(false)
          setLast(got.end)
          setHoles(got.hole ? [got.hole] : [])
          setBegun((n) => n + 1)
          setLines(got.lines)
        })
      } catch (e) {
        if (mine === turn && old) {
          if (keep === 'other') anew()
          else {
            lost(Date.now())
            stay()
          }
        }
        throw e
      }
    })
  const older = (left = true) => {
    const had = untrack(lines)
    if (untrack(first) || !had.length) return
    if (left) setStands('away')
    void run('older', async () => {
      const mine = turn
      const query = on?.query ?? { ...base(), since: since(Date.now()), until: iso(had[0].at + 1) }
      const got = await newest(untrack(env), on ? { ...query, cursor: on.cursor } : query, PAGE / 2)
      if (mine !== turn) return
      on = got.cursor ? { cursor: got.cursor, query } : null
      setFirst(!got.cursor)
      let next = join(got.lines, untrack(lines))
      if (next.length > MOST) {
        next = next.slice(0, MOST)
        // The newest are out of sight now: they are read again on the way down.
        setLast(false)
      }
      setLines(next)
    })
  }
  const newer = (pressed = false) => {
    const had = untrack(lines)
    // Not by itself: the list says its end again for each row more, and would ask for ever.
    if (pressed && untrack(failed) === 'first' && had.length) return void begin('same')
    if (untrack(last) && had.length) {
      setStands('end')
      clearTimeout(landing)
      if (early) landing = setTimeout(() => older(false), SETTLED)
      early = false
    }
    if (untrack(last) || !had.length || untrack(busy)) return
    // Before the lines are here: a list that keeps to its end would run to theirs.
    setDown(true)
    void run('newer', async () => {
      const mine = turn
      const got = await ahead(had[had.length - 1].at)
      if (mine !== turn) return
      // What was heard after a hole doesn't hide it: that is looked for now.
      if (got.end && !sound) setStreams((n) => n && n + 1)
      setLast(got.end)
      if (got.end) {
        setStands('end')
        setWaiting(0)
        setDown(false)
      }
      if (got.hole) setHoles((all) => [...all, got.hole as Hole])
      let next = join(untrack(lines), got.lines)
      if (next.length > MOST) {
        next = next.slice(-MOST)
        on = null
        setFirst(false)
      }
      setLines(next)
    })
  }

  // Another filter or another moment begins anew; coming back from another page doesn't.
  const wanted = createMemo((had: boolean) => had || looking(), false)
  let was: string | null = null
  createEffect(() => {
    const now = id()
    filter()
    at()
    if (!wanted()) return
    untrack(() => void begin(now === was ? 'other' : null))
    was = now
  })

  createEffect(() => {
    if (failed() !== 'first' || !looking() || !iii.env.online) return
    // Paused, what is there stays there until the person goes on.
    const soon = setTimeout(() => untrack(() => (live() || !lines().length) && void begin('same')), CHECK)
    onCleanup(() => clearTimeout(soon))
  })

  /** Lines that came by themselves. */
  const arrive = (more: LogLine[]) => {
    const f = untrack(filter)
    // They come as they were sent: two workers are a little out of step.
    const mine = more.filter((l) => passes(l, f)).sort((a, b) => a.at - b.at)
    if (!mine.length) return
    if (sound) known = Math.max(known, mine[mine.length - 1].at)
    if (came) return void came.push(...mine)
    if (!untrack(live) || !untrack(last) || away()) {
      setLast(false)
      return void setWaiting((n) => n + mine.length)
    }
    put(join(untrack(lines), mine))
  }

  // A line that is said between the reading and the stream is in neither: once both are there it is looked for.
  const settled = createMemo(() => busy() !== 'first' && failed() !== 'first')
  createEffect(() => {
    if (!streams() || !settled() || at().at !== null || !looking() || !iii.env.online) return
    let soon: ReturnType<typeof setTimeout> | undefined
    const mine = turn
    const look = async () => {
      // Paused, it is read when the person goes on.
      if (!untrack(live)) return
      const more = await after(known).catch(() => null)
      if (mine !== turn) return
      if (!more) {
        lost(known)
        soon = setTimeout(look, CHECK)
        return
      }
      const had = untrack(lines)
      const next = join(had, more.lines)
      // Further up nothing is put under the person: it is looked for once they are at the end.
      if (next.length > had.length && away()) return void setLast(false)
      known = Math.max(known, next[next.length - 1]?.at ?? 0)
      sound = true
      batch(() => {
        found()
        if (next.length === had.length) return
        if (!more.whole) setHoles((all) => [...all, { at: more.lines[0].at, text: 'Some lines were missed here' }])
        put(next)
      })
    }
    soon = setTimeout(look, SECOND)
    onCleanup(() => clearTimeout(soon))
  })

  // The present, for as long as somebody looks at it.
  const key = createMemo(() => `${id()} ${filter().worker ?? ''}`)
  const [round, setRound] = createSignal(0)
  /** What was listened to until nobody did. */
  let left: string | null = null
  /** So many streams in a row were over within a minute: each waits twice as long as the one before it. */
  let short = 0
  createEffect(() => {
    const mark = `${key()} ${at().turn}`
    round()
    // Nobody speaks in a stopped one: no stream is held for it.
    if (!looking() || !iii.env.online || at().at !== null || stopped()) return void setHow(null)
    // While nobody looked nothing was heard: at the end it begins anew, elsewhere the person goes on reading.
    if (untrack(() => live() && (left === mark || failed() === 'first')))
      untrack(() => (away() ? setLast(false) : void begin('same')))
    left = null
    sound = false
    const e = untrack(env)
    const f = untrack(filter)
    const id = `native-log-${Date.now()}-${++follows}`
    let [over, open] = [false, false]
    let held: LogLine[] = []
    let soon: ReturnType<typeof setTimeout> | undefined
    let poll: ReturnType<typeof setTimeout> | undefined
    let next: ReturnType<typeof setTimeout> | undefined
    const missed = (at: number, text: string) => {
      if (untrack(live) && !away()) setHoles((all) => [...all, { at, text }])
    }
    // Many at once are one drawing.
    const flush = () => {
      soon = undefined
      // More than fit between two drawings: the newest, and how many went by.
      const lost = held.length - PAGE
      if (lost > 0) missed(held[lost].at, `${many(lost, 'line')} went by too fast to show`)
      const now = lost > 0 ? held.slice(-PAGE) : held
      held = []
      arrive(now)
    }
    let heard = Date.now()
    let seen: ReadonlySet<string> = new Set()
    const ask = () => {
      if (over) return
      setHow('asked')
      poll = setTimeout(() => {
        void page(e, { ...queryOf(untrack(filter)), since: iso(heard - LATE), until: iso(Date.now() + SECOND) })
          .then((got) => {
            if (over) return
            const here = new Set(untrack(lines).map((l) => l.key))
            const fresh = got.lines.filter((l) => !seen.has(l.key) && !here.has(l.key))
            // Where the page begins with one that is known, it reaches back to all the others.
            if (got.cursor && fresh.length && fresh[0] === got.lines[0])
              missed(fresh[0].at, 'Some lines were missed here')
            heard = got.lines[got.lines.length - 1]?.at ?? heard
            seen = new Set(got.lines.map((l) => l.key))
            arrive(fresh)
          })
          .catch(() => undefined)
          .finally(ask)
      }, POLL)
    }
    const opens = () =>
      iii.call(LOG.follow, {
        environment_id: e.id,
        follow_id: id,
        ...(f.worker !== null && !SOURCE[f.worker] ? { worker: f.worker } : {}),
      })
    let alive: ReturnType<typeof setTimeout> | undefined
    /** One that is there is refused under its own name. An answer means that it was gone: what was said since is read. */
    const check = () => {
      const look = () =>
        void opens().then(
          () => void (over ? stop() : setRound((n) => n + 1)),
          () => void (!over && open && check()),
        )
      alive = setTimeout(look, CHECK)
    }
    // Also where one ends before its answer is there.
    let stood = Date.now()
    /** iii cloud ends each after five minutes, the worker after half an hour or when nobody answers it: another is opened. */
    const reopen = () => {
      short = Date.now() - stood < MINUTE ? short + 1 : 0
      const go = () => setRound((n) => n + 1)
      if (!short) return go()
      ask()
      next = setTimeout(go, Math.min(5 * MINUTE, POLL * 2 ** (short - 1)))
    }
    const stop = () => iii.call(LOG.unfollow, { follow_id: id }).catch(() => undefined)
    const off = iii.on(LOG.onLog, { filters: { 'input.follow_id': { $eq: id } } }, (raw) => {
      const event = obj(raw)
      if (over || event?.follow_id !== id) return
      if (event.type === 'end') {
        open = false
        clearTimeout(alive)
        // For any other reason there is none to have, and asking goes on.
        return /^(stream_ended|time_limit|unreachable)$/.test(String(event.reason)) ? void reopen() : ask()
      }
      if (event.type === 'gap') {
        const n = typeof event.missed === 'number' ? event.missed : 0
        return missed(Date.now(), `${n ? many(n, 'line') : 'Some lines'} ${n === 1 ? 'was' : 'were'} missed here`)
      }
      const l = readLogLine(event.line)
      if (l) {
        held.push(l)
        heard = l.at
      }
      // The worker says why where it left out all the words; else it is a secret that it knows.
      const why =
        told(event.unhidden) ?? (`${l?.text}${l?.body}`.includes('[redacted]') ? untrack(veiled) || VEILED : null)
      if (why) setVeiled(why)
      soon ??= setTimeout(flush, 300)
    })
    // Observe first, then open it: nothing falls between.
    void off.ready
      .then(() => (over ? null : opens()))
      .then((answer) => {
        if (!answer) return
        open = true
        if (over) return void stop()
        stood = Date.now()
        setHow('stream')
        setStreams((n) => n + 1)
        check()
      })
      .catch(ask)
    onCleanup(() => {
      over = true
      clearTimeout(soon)
      clearTimeout(poll)
      clearTimeout(next)
      clearTimeout(alive)
      off()
      left = mark
      if (open) void stop()
    })
  })

  return {
    lines,
    holes,
    live: () => live() && at().at === null,
    how,
    veiled,
    waiting,
    stands,
    busy,
    error,
    failed,
    first,
    last,
    down,
    older: () => older(),
    start: (whole) => {
      if (untrack(at).at === null && untrack(stands) === 'opening') early = true
      else older(!whole)
    },
    newer,
    follow: () => {
      setLive(true)
      setAt((x) => ({ at: null, turn: x.turn + 1 }))
    },
    pause: () => setLive(false),
    at,
    begun,
    goTo: (t) => {
      setLive(false)
      setAt((x) => ({ at: t, turn: x.turn + 1 }))
    },
    again: () => void begin(),
  }
}
