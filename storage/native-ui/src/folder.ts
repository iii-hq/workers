/** What is in a folder: read to its end a thousand at a time, sorted, as the rows of a List. */
import {
  batch,
  createEffect,
  createList,
  createSignal,
  type IconName,
  iii,
  onCleanup,
  untrack,
} from '@iii-dev/native-ui'
import { CHANGED, type Failure, failureOf, type Stored, storage } from './api'
import { filesTo } from './bring'
import { kindOf, look, nameOf } from './kinds'
import { sizeOf } from './words'

export type Order = 'name' | 'size' | 'date'

/** A row as its template reads it. */
export interface Row {
  key: string
  name: string
  icon: IconName
  folder: boolean
  size: string
  at: number | null
  selected: boolean
  /** A folder's: where files dropped on its row go. */
  to: string | null
}

interface Entry {
  file: Stored
  at: number
  /** The name as it sorts: without capitals, its numbers by their value. */
  as: string
}

export const sortable = (name: string) => name.toLowerCase().replace(/\d+/g, (d) => d.padStart(12, '0'))

/** Many files come one after another: the folder is read once they stop for this long. */
const SETTLE = 700

/** The most entries of a folder that the page reads. */
const MOST = 20_000

export function useFolder(bucket: string, prefix: string) {
  const rows = createList<Row>({ key: 'key' })
  const [loading, setLoading] = createSignal(true)
  const [reading, setReading] = createSignal(false)
  const [failure, setFailure] = createSignal<Failure | null>(null)
  const [order, setOrder] = createSignal<Order>('name')
  const [selected, setSelected] = createSignal<string | null>(null)
  const [seen, setSeen] = createSignal(0)
  const [slow, setSlow] = createSignal(false)
  let folders: string[] = []
  let entries: Entry[] = []
  /** Tells that `entries` changed, or their order. */
  const [listed, setListed] = createSignal(0)
  /** By their keys; a signal, so that what shows one of them hears that it is gone. */
  const [files, setFiles] = createSignal<ReadonlyMap<string, Stored>>(new Map())
  let turn = 0
  onCleanup(() => {
    turn = -1
  })

  const by: Record<Order, (a: Entry, b: Entry) => number> = {
    name: (a, b) => (a.as < b.as ? -1 : a.as > b.as ? 1 : 0),
    size: (a, b) => b.file.size - a.file.size || by.name(a, b),
    date: (a, b) => b.at - a.at || by.name(a, b),
  }
  const show = () => {
    const now = selected()
    entries.sort(by[order()])
    setListed((n) => n + 1)
    rows.set([
      ...folders.map((p) => ({
        key: p,
        name: nameOf(p),
        icon: 'folder' as const,
        folder: true,
        size: '',
        at: null,
        selected: p === now,
        to: filesTo(bucket, p) ?? null,
      })),
      ...entries.map(({ file, at }) => ({
        key: file.key,
        name: nameOf(file.key),
        icon: look(kindOf(file.key, file.content_type)).icon,
        folder: false,
        size: sizeOf(file.size),
        at,
        selected: file.key === now,
        to: null,
      })),
    ])
  }

  const read = async () => {
    const mine = ++turn
    const all = { folders: [] as string[], entries: [] as Entry[] }
    let cursor: string | null = null
    setReading(true)
    setSeen(0)
    // The first look at a folder of thousands takes a second or two: a wait that long says what it is.
    const patience = setTimeout(() => mine === turn && setSlow(true), 500)
    try {
      do {
        const page = await storage.list(bucket, prefix, cursor)
        if (mine !== turn) return
        cursor = page.next_cursor
        all.folders.push(...page.common_prefixes)
        for (const o of page.objects) {
          // A folder's own marker is no file of it.
          if (o.key.endsWith('/')) continue
          all.entries.push({ file: { ...o, bucket }, at: Date.parse(o.last_modified), as: sortable(nameOf(o.key)) })
        }
        setSeen(all.entries.length)
        // The first thousand is on screen at once; the rest comes in one go when all of it is there.
        if (rows.items().length && cursor) continue
        folders = [...all.folders].sort((a, b) => (sortable(a) < sortable(b) ? -1 : 1))
        entries = [...all.entries]
        batch(() => {
          setFiles(new Map(entries.map((e) => [e.file.key, e.file])))
          show()
          setLoading(false)
          setFailure(null)
        })
      } while (cursor && all.entries.length < MOST)
    } catch (why) {
      if (mine !== turn) return
      batch(() => {
        setLoading(false)
        setFailure(failureOf(why))
      })
    } finally {
      clearTimeout(patience)
      if (mine === turn)
        batch(() => {
          setReading(false)
          setSlow(false)
        })
    }
  }
  // Read when it shows, and again when something of the bucket changed: an agent's file, one the person dropped here.
  createEffect(() => {
    if (!iii.env.visible || !iii.env.online) return
    let settle: number | undefined
    const leave = iii.on(CHANGED, { filters: { 'input.bucket': { $eq: bucket } } }, () => {
      clearTimeout(settle)
      settle = setTimeout(() => void read(), SETTLE)
    })
    onCleanup(() => {
      clearTimeout(settle)
      leave()
    })
    untrack(() => void read())
  })

  return {
    rows,
    loading,
    reading,
    /** It takes longer than a person waits without a word. */
    slow,
    /** How many files were read so far. */
    seen,
    failure,
    order,
    selected,
    read,
    file: (key: string) => files().get(key),
    /** Its files as they are in the list; what reads them hears of a change. */
    files: () => {
      listed()
      return entries.map((e) => e.file)
    },
    taken: (name: string) => files().has(prefix + name) || folders.includes(`${prefix}${name}/`),
    sort(next: Order) {
      setOrder(next)
      show()
    },
    pick(key: string | null) {
      const before = selected()
      const has = (k: string) => files().has(k) || folders.includes(k)
      if (before === key) return
      if (before !== null && has(before)) rows.update(before, { selected: false })
      if (key !== null && has(key)) rows.update(key, { selected: true })
      setSelected(key)
    },
  }
}

export type Folder = ReturnType<typeof useFolder>
