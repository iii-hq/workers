/**
 * Files and folders by name. No service can search, so the worker goes through each bucket's list, a second at a time,
 * and nothing runs once nobody asks. A bucket counts as looked at only when its end was reached: until then, and for one
 * that couldn't be read, the page says so and never "nothing".
 */
import { batch, createEffect, createList, createMemo, createSignal, iii, onCleanup, untrack } from '@iii-dev/native-ui'
import { type Failure, failureOf, type Stored, storage } from './api'
import { folderOf, nameOf } from './kinds'
import { buckets, bucketsFailed, readBuckets } from './latest'
import { faceOf } from './piece'
import { sizeOf } from './words'

/** A bucket on its way through a search. */
export interface Look {
  bucket: string
  /** `rest`: it waits for the person; `failed`: it stopped where it couldn't go on. */
  state: 'looking' | 'rest' | 'done' | 'failed'
  looked: number
  /** Where it goes on. */
  next: string | null
  /** How far it goes before it asks. */
  until: number
  /** Folders that have the words lie deeper than the worker names. */
  deeper: boolean
  failure?: Failure
}

/** A folder (`kind` 0) or a file (1) that was found, as the rows of the List read it. */
export type Hit = {
  id: string
  kind: 0 | 1
  bucket: string
  key: string
  where: string
  big: string
  at: number | null
} & Pick<ReturnType<typeof faceOf>, 'name' | 'mime' | 'size' | 'file' | 'pictures'>

const hitOf = (bucket: string, key: string, file?: Stored): Hit => {
  const { over: _, said: _s, ...face } = faceOf(file ?? { bucket, key, size: 0, etag: '', last_modified: '' })
  return {
    ...face,
    ...(file ? {} : { file: null, pictures: null }),
    id: `${bucket}/${key}`,
    kind: file ? 1 : 0,
    bucket,
    key,
    name: nameOf(key),
    where: `${bucket}/${folderOf(file ? key : key.slice(0, -1))}`,
    big: file ? sizeOf(file.size) : '',
    at: file ? Date.parse(file.last_modified) : null,
  }
}

/** The pause in the typing after which it looks. */
const PAUSE = 300
/** What comes this soon after the first that is found is put in order with it. */
const GATHER = 300
/** So long at most stay the rows of the words before. */
const STALE = 1000
/** So many buckets are looked in at once. */
const AT_ONCE = 6
/** So many files are listed before the person goes on down the list. */
const PAGE = 200
/** A service's bucket larger than this asks before it goes on: each thousand files are a question that is paid for. */
const FAR = 50_000
const farOf = (bucket: string) => (buckets()?.find((b) => b.name === bucket)?.provider === 'local' ? Infinity : FAR)

export function useFind(only: () => string | undefined) {
  const hits = createList<Hit>({ key: 'id', kind: 'kind' })
  const files = new Map<string, Stored>()
  const [text, setText] = createSignal('')
  /** The words the hits are of; "" before the first search. */
  const [asked, setAsked] = createSignal('')
  const [looks, setLooks] = createSignal<readonly Look[]>([])
  const [wanted, setWanted] = createSignal(PAGE)
  let turn = 0
  let running = 0
  let gather: 'none' | 'on' | 'over' = 'none'
  let first: Hit[] = []
  /** The hits on screen are still those of the words before. */
  let old = false
  let known = new Set<string>()
  onCleanup(() => {
    turn = -1
  })

  const put = (bucket: string, change: Partial<Look>) =>
    setLooks(looks().map((l) => (l.bucket === bucket ? { ...l, ...change } : l)))
  const show = (added: Hit[]) => {
    const fresh = added.filter((h) => !known.has(h.id) && known.add(h.id))
    if (old) hits.set(fresh)
    else if (fresh.length) hits.splice(hits.items().length, 0, ...fresh)
    old = false
  }
  /**
   * What the first answers found is put on screen together, the newest of every bucket first; later ones go under it, as
   * nothing may move under a finger.
   */
  const settle = (found: Hit[]) => {
    first.push(...found)
    if (found.length && gather === 'none') {
      const mine = turn
      gather = 'on'
      setTimeout(() => mine === turn && flush(), GATHER)
    }
    if (gather === 'over' || first.length >= PAGE || !looks().some((l) => l.state === 'looking')) flush()
  }
  const flush = () => {
    show(first.sort((a, b) => a.kind - b.kind || (b.at ?? 0) - (a.at ?? 0)))
    first = []
    gather = 'over'
  }

  const step = async (mine: number, l: Look) => {
    running++
    try {
      const f = await storage.find(l.bucket, asked(), l.next)
      if (mine !== turn) return
      const looked = l.looked + f.looked
      batch(() => {
        const found = f.folders.map((key) => hitOf(l.bucket, key))
        for (const o of f.objects) {
          const file = { ...o, bucket: l.bucket }
          files.set(`${l.bucket}/${o.key}`, file)
          found.push(hitOf(l.bucket, o.key, file))
        }
        put(l.bucket, {
          looked,
          deeper: l.deeper || !!f.deeper,
          next: f.next_cursor,
          state: !f.next_cursor ? 'done' : looked >= l.until ? 'rest' : 'looking',
        })
        settle(found)
      })
    } catch (why) {
      if (mine !== turn) return
      batch(() => {
        put(l.bucket, { state: 'failed', failure: failureOf(why) })
        settle([])
      })
    } finally {
      if (mine === turn) {
        running--
        busy.delete(l.bucket)
        go()
      }
    }
  }
  const busy = new Set<string>()
  /** Asks for as many buckets as may be asked at once, while there is somebody to look and room for what is found. */
  const go = () => {
    if (!asked() || !iii.env.visible || !iii.env.online) return
    if (!old && hits.items().length + first.length >= wanted()) return
    for (const l of looks()) {
      if (running >= AT_ONCE) return
      if (l.state !== 'looking' || busy.has(l.bucket)) continue
      busy.add(l.bucket)
      void step(turn, l)
    }
  }

  const start = async (words: string) => {
    const mine = ++turn
    running = 0
    first = []
    gather = 'none'
    // Rows of the words before stay until there is something to put in their place, or this long.
    if (words) setTimeout(() => mine === turn && old && show([]), STALE)
    busy.clear()
    known = new Set()
    old = hits.items().length > 0
    if (words && !buckets()) await readBuckets()
    if (mine !== turn) return
    const one = only()
    const names = one === undefined ? (buckets() ?? []).map((b) => b.name) : [one]
    batch(() => {
      setAsked(words)
      setWanted(PAGE)
      setLooks(
        words
          ? names.map((bucket): Look => {
              return { bucket, state: 'looking', looked: 0, next: null, until: farOf(bucket), deeper: false }
            })
          : [],
      )
      if (!words || !names.length) show([])
    })
    go()
  }

  // The words once the typing rests, or another place to look in at once.
  createEffect(() => {
    const words = text().trim().replace(/\s+/g, ' ')
    const pause = setTimeout(() => words !== untrack(asked) && void start(words), PAUSE)
    onCleanup(() => clearTimeout(pause))
  })
  createEffect<string | undefined | null>((was) => {
    const now = only()
    if (was !== null && was !== now && untrack(asked)) untrack(() => void start(asked()))
    return now
  }, null)
  createEffect(() => {
    if (iii.env.visible && iii.env.online) untrack(go)
  })

  return {
    hits,
    /** The file behind a hit; none for a folder. */
    file: (hit: Hit) => files.get(hit.id),
    text,
    setText,
    asked,
    looks,
    /** Nobody could say which buckets there are. */
    failure: createMemo(() => (asked() && !buckets() ? bucketsFailed() : null)),
    /** It goes on by itself. */
    looking: createMemo(() => looks().some((l) => l.state === 'looking') && hits.items().length < wanted()),
    /** The person went down to the last one. */
    more() {
      if (hits.items().length < wanted()) return
      setWanted(hits.items().length + PAGE)
      go()
    },
    /** Goes on in a bucket that stopped. */
    goOn(bucket: string) {
      const l = looks().find((o) => o.bucket === bucket)
      if (!l) return
      put(bucket, { state: 'looking', failure: undefined, until: l.looked + farOf(bucket) })
      go()
    },
    /** From the start, the buckets too. */
    again: () => void readBuckets().then(() => start(asked())),
  }
}

export type Find = ReturnType<typeof useFind>
