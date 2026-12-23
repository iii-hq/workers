/** Go to any key: scopes and keys by any part of their name. */

import {
  type Bound,
  batch,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  List,
  ListRow,
  on,
  onCleanup,
  Page,
  Show,
  Spinner,
  Text,
  TextField,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { state } from '../api'
import { idOf } from '../doubts'
import type { Scope } from '../families'
import { precedes } from '../feed'
import { clip, count, listed, plural } from '../format'
import { loadScopes, pages, scopes, scopesError, useLive } from '../live'
import { Failed } from '../ui'

/** Keys read at most: the names of a larger store do not fit a phone's memory. */
const MAX_KEYS = 50_000
const MAX_SCOPES = 300
const MAX_FOUND = 200
/** Of the scopes not read, the last ones (the largest) are asked which of their keys begin with the text, a few of each. */
const MAX_ASKED = 8
const ASKED_KEYS = 10
/** Typing goes on: not a call for each letter. */
const WAIT = 300
/** Keys that came and went are put in the names together. */
const GATHER = 1000
/** Names are read again for them a tenth of the time at most; never a pause longer than this. */
const MAX_PAUSE = 30_000
/** The keys of a scope are quiet when none comes or goes for this, in ms. */
const QUIET = 2000
/** Keys whose last change is remembered, to know a late one. */
const MAX_TOLD = 10_000

interface Names {
  scope: string
  keys: string[]
}

interface Hit {
  id: string
  scope: string
  /** null: the scope itself. */
  key: string | null
  title: string
  subtitle: string
  icon: string
}

const scopeHit = ({ name, keys }: Scope): Hit => ({
  id: JSON.stringify([name]),
  scope: name,
  key: null,
  title: clip(name, 300),
  subtitle: plural(keys, 'key'),
  icon: 'database',
})
const keyHit = (scope: string, key: string): Hit => ({
  id: JSON.stringify([scope, key]),
  scope,
  key,
  title: clip(key, 300),
  subtitle: clip(scope, 300),
  icon: 'key',
})

/** The small ones first. Few sizes are sorted, not thousands of scopes. */
function bySize(list: readonly Scope[]): Scope[] {
  const sizes = new Map<number, Scope[]>()
  for (const scope of list) {
    const same = sizes.get(scope.keys)
    if (same) same.push(scope)
    else sizes.set(scope.keys, [scope])
  }
  return [...sizes.keys()].sort((a, b) => a - b).flatMap((size) => sizes.get(size) ?? [])
}

/** The scopes whose names are read, the small ones first so that more of them fit, and the ones left out. */
function chosen(list: readonly Scope[]): { read: Scope[]; left: Scope[] } {
  const read: Scope[] = []
  const left: Scope[] = []
  let total = 0
  for (const scope of bySize(list)) {
    const fits = read.length < MAX_SCOPES && total + scope.keys <= MAX_KEYS
    if (fits) total += scope.keys
    ;(fits ? read : left).push(scope)
  }
  return { read, left }
}

const sameNames = (some: readonly string[], others: readonly string[]) =>
  some.length === others.length && some.every((name) => others.includes(name))

/** Calls `each` for every item, four at a time. */
async function inTurns<T>(items: readonly T[], each: (item: T) => Promise<void>): Promise<void> {
  let next = 0
  const go = async () => {
    while (next < items.length) await each(items[next++])
  }
  await Promise.all([go(), go(), go(), go()])
}

export function SearchPage() {
  useLive()
  const page = usePage()
  const [text, setText] = createSignal('')
  const [names, setNames] = createSignal<readonly Names[]>([])
  const [reading, setReading] = createSignal(true)
  /** The scopes whose names were not read, the largest last: too many, or they failed. */
  const [skipped, setSkipped] = createSignal<readonly Scope[]>([])
  /** Of those, the keys that begin with the text, once asked. */
  const [further, setFurther] = createSignal<{ prefix: string; read: number; names: readonly Names[] } | null>(null)
  const rows = createList<Hit>({ key: 'id' })

  /** How many keys each scope has, by the last list of them. */
  let sizes: ReadonlyMap<string, number> = new Map()
  /**
   * Says that the names of these scopes are not all here: the largest are
   * asked for what is typed. Before the ones as large that were there, which
   * may have been asked already.
   */
  const leaveOut = (...scopes: Scope[]) => {
    const now = new Set(scopes.map(({ name }) => name))
    setSkipped((all) => bySize([...scopes, ...all.filter(({ name }) => !now.has(name))]))
  }
  /** Puts the names of a scope among the ones there are; it is left out when they are too many by now. */
  const keep = (scope: string, keys: string[]) => {
    const others = names().filter((one) => one.scope !== scope)
    const size = others.reduce((sum, one) => sum + one.keys.length, keys.length)
    batch(() => {
      if (others.length >= MAX_SCOPES || size > MAX_KEYS) {
        setNames(others)
        return leaveOut({ name: scope, keys: keys.length })
      }
      const mine = { scope, keys }
      const there = others.length < names().length
      setNames(there ? names().map((one) => (one.scope === scope ? mine : one)) : [...others, mine])
      if (skipped().some(({ name }) => name === scope)) setSkipped((all) => all.filter(({ name }) => name !== scope))
    })
  }

  /** The scopes whose names are on their way. */
  let coming = new Set<string>()
  /**
   * Keys heard coming (true) or going since the names of their scope were
   * asked for, by scope; null: what was heard does not say what there is, and
   * the names are read again.
   */
  const moved = new Map<string, Map<string, boolean> | null>()
  /** The last change heard of each key, and its place: one heard later may be older. */
  const told = new Map<string, { order: number | null; came: boolean }>()
  /**
   * Scopes with keys that came and went without a place, by when the first and
   * the last did. They go in turn, so they were heard in order, or late: the
   * names are read again once the scope is quiet, or after a long time.
   */
  const unplaced = new Map<string, { first: number; last: number }>()
  let gather: number | undefined
  /** No names are read again before this, epoch ms. */
  let rested = 0
  const patchSoon = () => {
    gather ??= setTimeout(patch, GATHER)
  }
  let run = 0
  /** The run whose scopes are the ones left out: what was asked in one before is asked again. */
  const [reads, setReads] = createSignal(0)
  /** Reads the names of a scope; one whose names do not come is left out, with the ones it had. */
  const readNames = async (scope: string): Promise<void> => {
    const mine = run
    // What was heard until now is in the answer.
    moved.delete(scope)
    unplaced.delete(scope)
    let keys: string[] | null = null
    try {
      keys = await state.keys(scope)
    } catch {}
    if (mine !== run) return
    coming.delete(scope)
    if (keys) keep(scope, keys)
    else {
      const had = names().find((one) => one.scope === scope)?.keys.length
      leaveOut({ name: scope, keys: sizes.get(scope) ?? had ?? 0 })
    }
    // It, or one that waited for its place.
    if (moved.size) patchSoon()
  }
  /** Puts what was heard in the names; a scope that is new since they were read is read. */
  const patch = () => {
    gather = undefined
    const now = Date.now()
    for (const [scope, { first, last }] of unplaced) {
      if (now - last >= QUIET || now - first >= MAX_PAUSE) moved.set(scope, null)
      else patchSoon()
    }
    const had = new Map(names().map(({ scope, keys }) => [scope, keys]))
    const left = new Set(skipped().map(({ name }) => name))
    // The ones on their way have their places too.
    let free = MAX_SCOPES - new Set([...had.keys(), ...coming]).size
    const again: string[] = []
    const over: Scope[] = []
    batch(() => {
      for (const [scope, changes] of [...moved]) {
        if (coming.has(scope)) continue
        const was = had.get(scope)
        const enough = was && changes && !left.has(scope)
        // The last places are of ones on their way, or asked for just now, which may not come: it waits for them.
        if (!was && !left.has(scope) && free <= 0 && (coming.size || again.length) && had.size < MAX_SCOPES) continue
        const asks = !enough && (was || (!left.has(scope) && free > 0))
        if (asks && now < rested) {
          patchSoon()
          continue
        }
        // Its place is taken once it is on its way: one that waits to rest keeps none.
        if (asks && !was) free--
        moved.delete(scope)
        if (!enough) unplaced.delete(scope)
        if (enough) {
          const keys = new Set(was)
          for (const [key, came] of changes) came ? keys.add(key) : keys.delete(key)
          keep(scope, [...keys])
        } else if (asks) again.push(scope)
        else if (!left.has(scope)) over.push({ name: scope, keys: sizes.get(scope) ?? 0 })
      }
      if (over.length) leaveOut(...over)
    })
    if (!again.length) return
    for (const scope of again) coming.add(scope)
    const began = Date.now()
    const mine = run
    void inTurns(again, async (scope) => {
      if (mine === run) await readNames(scope)
    }).then(() => {
      // A tenth of the time, however many come and go.
      rested = Date.now() + Math.min(MAX_PAUSE, 10 * (Date.now() - began))
    })
  }
  onCleanup(
    pages.listen(({ type, scope, key, order }) => {
      if (type === 'updated') return
      const id = idOf(scope, key)
      const came = type === 'created'
      const last = told.get(id)
      if (last && last.order !== null && order !== null && precedes(order, last.order)) return
      // Without places, a key that comes when it is there, or goes when it is not, was not heard in order.
      const unsure = last !== undefined && (last.order === null || order === null)
      const sure = !unsure || (last.order === order && last.came !== came)
      if (unsure) unplaced.set(scope, { first: unplaced.get(scope)?.first ?? Date.now(), last: Date.now() })
      told.delete(id)
      told.set(id, { order, came })
      if (told.size > MAX_TOLD) told.delete(told.keys().next().value as string)
      const keys = moved.has(scope) ? moved.get(scope) : new Map<string, boolean>()
      if (sure && keys) moved.set(scope, keys.set(key, came))
      else moved.set(scope, null)
      patchSoon()
    }),
  )
  // What was heard before a time unheard says nothing of now.
  createEffect(
    on(
      pages.epoch,
      () => {
        moved.clear()
        told.clear()
        unplaced.clear()
      },
      { defer: true },
    ),
  )
  onCleanup(() => {
    run++
    clearTimeout(gather)
  })

  const read = async (list: readonly Scope[]) => {
    const mine = ++run
    const { read, left } = chosen(list)
    coming = new Set(read.map(({ name }) => name))
    batch(() => {
      // Read again, the names from before stay until the new ones come.
      setNames((all) => all.filter(({ scope }) => coming.has(scope)))
      setSkipped(left)
      setReads(mine)
      setReading(true)
    })
    await inTurns(read, async ({ name }) => {
      if (mine === run) await readNames(name)
    })
    if (mine === run) setReading(false)
  }
  /** The scopes as they are now: the ones not heard of are read as well, and the ones left out have their size. */
  const catchUp = (list: readonly Scope[]) => {
    const left = skipped()
    const known = new Set([...names().map(({ scope }) => scope), ...left.map(({ name }) => name), ...coming])
    for (const { name } of list) {
      if (known.has(name) || moved.has(name)) continue
      moved.set(name, null)
      patchSoon()
    }
    const now = left.map(({ name, keys }) => ({ name, keys: sizes.get(name) ?? keys }))
    if (now.some(({ keys }, i) => keys !== left[i].keys)) setSkipped(bySize(now))
  }
  // Read once each time changes begin to be heard: what comes after is heard.
  let began = -1
  createEffect(() => {
    const list = scopes()
    const now = untrack(pages.epoch)
    if (!list) return
    sizes = new Map(list.map(({ name, keys }) => [name, keys]))
    if (began === now) return untrack(() => catchUp(list))
    began = now
    void untrack(() => read(list))
  })

  const largest = createMemo(
    () =>
      skipped()
        .slice(-MAX_ASKED)
        .map(({ name }) => name),
    [],
    { equals: sameNames },
  )
  createEffect(() => {
    const prefix = text().trim()
    const read = reads()
    const had = () => {
      const last = untrack(further)
      return last?.prefix === prefix && last.read === read ? last.names : []
    }
    // What was found for the same text stays: only the scopes that are new among the largest are asked.
    if (untrack(further)?.prefix !== prefix) setFurther(null)
    const left = largest().filter((name) => !had().some(({ scope }) => scope === name))
    if (!prefix || !left.length) return
    const old = () => run !== read || untrack(text).trim() !== prefix
    const timer = setTimeout(async () => {
      const found: Names[] = []
      await inTurns(left, async (name) => {
        if (old()) return
        try {
          const { entries } = await state.entries(name, { prefix, limit: ASKED_KEYS })
          found.push({ scope: name, keys: entries.map((entry) => entry.key) })
        } catch {}
      })
      if (old()) return
      const others = had().filter(({ scope }) => !left.includes(scope))
      setFurther({ prefix, read, names: [...others, ...found] })
    }, WAIT)
    onCleanup(() => clearTimeout(timer))
  })

  const found = createMemo(() => {
    const wanted = text().trim().toLowerCase()
    const hits: Hit[] = []
    let total = 0
    if (!wanted) return { hits, total }
    for (const scope of scopes() ?? []) {
      if (scope.name.toLowerCase().includes(wanted) && ++total <= MAX_FOUND) hits.push(scopeHit(scope))
    }
    // What they were asked for begins with it. One read before may have its names here too.
    const had = new Map(names().map(({ scope, keys }) => [scope, keys]))
    const more = further()?.names ?? []
    const left = new Set(more.length ? skipped().map(({ name }) => name) : [])
    const asked = more
      .filter(({ scope }) => left.has(scope))
      .map(({ scope, keys }) => {
        const mine = had.get(scope)
        return { scope, keys: mine ? keys.filter((key) => !mine.includes(key)) : keys }
      })
    for (const { scope, keys } of [...asked, ...names()]) {
      for (const key of keys)
        if (key.toLowerCase().includes(wanted) && ++total <= MAX_FOUND) hits.push(keyHit(scope, key))
    }
    return { hits, total }
  })
  createEffect(() => rows.set(found().hits))

  const searched = () => {
    const keys = names().reduce((sum, scope) => sum + scope.keys.length, 0)
    const { total } = found()
    const what = `${plural(keys, 'key')} in ${plural(names().length, 'scope')}`
    const said = [
      total > MAX_FOUND ? `The first ${count(MAX_FOUND)} of ${count(total)}.` : '',
      `${reading() ? 'Reading the names:' : 'Searched'} ${what}.`,
    ]
    const left = skipped()
    if (left.length) {
      said.push(
        further() ? `In ${listed(largest(), 4)}, only keys that begin with it.` : '',
        left.length > (further() ? largest().length : 0)
          ? `${plural(left.length - (further() ? largest().length : 0), 'scope')} not searched: open one to search it.`
          : '',
      )
    }
    return said.filter(Boolean).join(' ')
  }
  const open = (hit: Hit) =>
    hit.key === null
      ? page.replace('scope', { scope: hit.scope })
      : page.replace('key', { scope: hit.scope, key: hit.key })
  return (
    <Page title="Go to any key">
      <Column padding={[12, 16]}>
        <TextField
          testTag="search-text"
          value={text()}
          placeholder="Part of a scope or a key"
          leadingIcon="search"
          keyboard="search"
          imeAction="go"
          clearable
          autofocus
          onChange={setText}
          onSubmit={() => {
            const [first] = found().hits
            if (first) open(first)
          }}
        />
      </Column>
      <Show when={!scopes() && scopesError()}>
        {(why) => <Failed what="The scopes could not be read" why={why()} retry={() => void loadScopes()} />}
      </Show>
      <List
        testTag="found"
        weight={1}
        dividers
        source={rows}
        templates={[
          (row: Bound<Hit>) => (
            <ListRow icon={row.icon} title={row.title} subtitle={row.subtitle} chevron onPress={open} />
          ),
        ]}
        empty={
          <Text testTag="found-none" role="small" tone="muted" align="center" padding={24}>
            {!text().trim()
              ? ''
              : reading()
                ? 'Nothing yet'
                : skipped().length
                  ? 'Not found in what was searched'
                  : 'No scope or key has that in its name'}
          </Text>
        }
        footer={
          <Column align="center" gap={8} padding={16}>
            <Show when={reading()}>
              <Spinner />
            </Show>
            <Text testTag="searched" role="small" tone="muted" align="center">
              {searched()}
            </Text>
          </Column>
        }
      />
    </Page>
  )
}
