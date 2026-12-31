/** What is in a folder: read to its end a thousand at a time, sorted, as the rows of a List. */
import { batch, createList, createSignal, type IconName, onCleanup } from '@iii-dev/native-ui'
import { type Failure, failureOf, type Stored, storage } from './api'
import { sizeOf } from './files'
import { kindOf, look, nameOf } from './kinds'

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
}

interface Entry {
  file: Stored
  at: number
  /** The name as it sorts: without capitals, its numbers by their value. */
  as: string
}

export const sortable = (name: string) => name.toLowerCase().replace(/\d+/g, (d) => d.padStart(12, '0'))

/** The most entries of a folder that the page reads. */
const MOST = 20_000

export function useFolder(bucket: string, prefix: string) {
  const rows = createList<Row>({ key: 'key' })
  const [loading, setLoading] = createSignal(true)
  const [reading, setReading] = createSignal(false)
  const [failure, setFailure] = createSignal<Failure | null>(null)
  const [order, setOrder] = createSignal<Order>('name')
  const [selected, setSelected] = createSignal<string | null>(null)
  let folders: string[] = []
  let entries: Entry[] = []
  let files = new Map<string, Stored>()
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
    rows.set([
      ...folders.map((p) => ({
        key: p,
        name: nameOf(p),
        icon: 'folder' as const,
        folder: true,
        size: '',
        at: null,
        selected: false,
      })),
      ...entries.map(({ file, at }) => ({
        key: file.key,
        name: nameOf(file.key),
        icon: look(kindOf(file.key, file.content_type)).icon,
        folder: false,
        size: sizeOf(file.size),
        at,
        selected: file.key === now,
      })),
    ])
  }

  const read = async () => {
    const mine = ++turn
    const all = { folders: [] as string[], entries: [] as Entry[] }
    let cursor: string | null = null
    setReading(true)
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
        // The first thousand is on screen at once; the rest comes in one go when all of it is there.
        if (rows.items().length && cursor) continue
        folders = [...all.folders].sort((a, b) => (sortable(a) < sortable(b) ? -1 : 1))
        entries = [...all.entries]
        files = new Map(entries.map((e) => [e.file.key, e.file]))
        batch(() => {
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
      if (mine === turn) setReading(false)
    }
  }
  void read()

  return {
    rows,
    loading,
    reading,
    failure,
    order,
    selected,
    read,
    file: (key: string) => files.get(key),
    taken: (name: string) => files.has(prefix + name) || folders.includes(`${prefix}${name}/`),
    sort(next: Order) {
      setOrder(next)
      show()
    },
    pick(key: string | null) {
      const before = selected()
      if (before !== null) rows.update(before, { selected: false })
      if (key !== null) rows.update(key, { selected: true })
      setSelected(key)
    },
  }
}
