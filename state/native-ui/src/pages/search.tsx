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

/** The scopes whose names are read, the small ones first so that more of them fit, and the ones left out. */
function chosen(list: readonly Scope[]): { read: Scope[]; left: Scope[] } {
  const bySize = new Map<number, Scope[]>()
  for (const scope of list) {
    const same = bySize.get(scope.keys)
    if (same) same.push(scope)
    else bySize.set(scope.keys, [scope])
  }
  const read: Scope[] = []
  const left: Scope[] = []
  let total = 0
  for (const size of [...bySize.keys()].sort((a, b) => a - b)) {
    for (const scope of bySize.get(size) ?? []) {
      const fits = read.length < MAX_SCOPES && total + size <= MAX_KEYS
      if (fits) total += size
      ;(fits ? read : left).push(scope)
    }
  }
  return { read, left }
}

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
  /** The scopes whose names were not read: too many, or they failed. */
  const [skipped, setSkipped] = createSignal<readonly Scope[]>([])
  /** Of those, the keys that begin with the text, once asked. */
  const [further, setFurther] = createSignal<{ names: readonly Names[]; all: boolean } | null>(null)
  const rows = createList<Hit>({ key: 'id' })

  /** Says that the names of a scope with so many keys are not all here: it is asked for what is typed. */
  const leaveOut = (scope: string, keys: number) =>
    setSkipped((all) => [...all.filter(({ name }) => name !== scope), { name: scope, keys }])
  /** Puts the names of a scope among the ones there are; it is left out when they are too many by now. */
  const keep = (scope: string, keys: string[]) => {
    const others = names().filter((one) => one.scope !== scope)
    const size = others.reduce((sum, one) => sum + one.keys.length, keys.length)
    batch(() => {
      if (others.length >= MAX_SCOPES || size > MAX_KEYS) {
        setNames(others)
        return leaveOut(scope, keys.length)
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
  /** The place of the last change heard of each key: one heard later may be older. */
  const told = new Map<string, number | null>()
  let gather: number | undefined
  /** No names are read again before this, epoch ms. */
  let rested = 0
  const patchSoon = () => {
    gather ??= setTimeout(patch, GATHER)
  }
  let run = 0
  /** Reads the names of a scope; one whose names do not come is left out, with the ones it had. */
  const readNames = async (scope: string): Promise<void> => {
    const mine = run
    // What was heard until now is in the answer.
    moved.delete(scope)
    let keys: string[] | null = null
    try {
      keys = await state.keys(scope)
    } catch {}
    if (mine !== run) return
    coming.delete(scope)
    keys ? keep(scope, keys) : leaveOut(scope, names().find((one) => one.scope === scope)?.keys.length ?? 0)
    if (moved.has(scope)) patchSoon()
  }
  /** Puts what was heard in the names; a scope that is new since they were read is read. */
  const patch = () => {
    gather = undefined
    const had = new Map(names().map(({ scope, keys }) => [scope, keys]))
    const left = new Set(skipped().map(({ name }) => name))
    const again: string[] = []
    batch(() => {
      for (const [scope, changes] of [...moved]) {
        if (coming.has(scope)) continue
        const was = had.get(scope)
        const enough = was && changes && !left.has(scope)
        const asks = !enough && (was || (!left.has(scope) && had.size < MAX_SCOPES))
        if (asks && Date.now() < rested) {
          patchSoon()
          continue
        }
        moved.delete(scope)
        if (enough) {
          const keys = new Set(was)
          for (const [key, came] of changes) came ? keys.add(key) : keys.delete(key)
          keep(scope, [...keys])
        } else if (asks) again.push(scope)
        else if (!left.has(scope)) leaveOut(scope, 0)
      }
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
      const last = told.get(id)
      const sure = last === undefined || (last !== null && order !== null)
      if (last != null && order !== null && precedes(order, last)) return
      told.delete(id)
      told.set(id, order)
      if (told.size > MAX_TOLD) told.delete(told.keys().next().value as string)
      const keys = moved.has(scope) ? moved.get(scope) : new Map<string, boolean>()
      if (sure && keys) moved.set(scope, keys.set(key, type === 'created'))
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
      setReading(true)
    })
    await inTurns(read, async ({ name }) => {
      if (mine === run) await readNames(name)
    })
    if (mine === run) setReading(false)
  }
  // Once each time changes begin to be heard: what comes after is heard.
  let began = -1
  createEffect(() => {
    const list = scopes()
    const now = untrack(pages.epoch)
    if (!list || began === now) return
    began = now
    void untrack(() => read(list))
  })

  const largest = createMemo(() => [...skipped()].slice(-MAX_ASKED))
  createEffect(() => {
    const prefix = text().trim()
    const asked = largest()
    setFurther(null)
    if (!prefix || !asked.length) return
    let old = false
    const timer = setTimeout(async () => {
      const found: Names[] = []
      let all = asked.length === skipped().length
      await inTurns(asked, async ({ name }) => {
        if (old) return
        try {
          const { entries, next } = await state.entries(name, { prefix, limit: ASKED_KEYS })
          found.push({ scope: name, keys: entries.map((entry) => entry.key) })
          if (next !== null) all = false
        } catch {
          all = false
        }
      })
      if (!old) setFurther({ names: found, all })
    }, WAIT)
    onCleanup(() => {
      old = true
      clearTimeout(timer)
    })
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
    const asked = (further()?.names ?? []).map(({ scope, keys }) => {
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
        further()
          ? `In ${listed(
              largest().map((scope) => scope.name),
              4,
            )}, only keys that begin with it.`
          : '',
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
