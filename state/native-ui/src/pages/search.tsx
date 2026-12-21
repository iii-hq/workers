/** Go to any key: scopes and keys by any part of their name. */

import {
  type Bound,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  List,
  ListRow,
  onCleanup,
  Page,
  Show,
  Spinner,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { state } from '../api'
import type { Scope } from '../families'
import { clip, count, listed, plural } from '../format'
import { loadScopes, scopes, scopesError, useLive } from '../live'
import { Failed } from '../ui'

/** Keys read at most: the names of a larger store do not fit a phone's memory. */
const MAX_KEYS = 50_000
const MAX_SCOPES = 300
const MAX_FOUND = 200
/** Of the scopes not read, the largest are asked which of their keys begin with the text, a few of each. */
const MAX_ASKED = 8
const ASKED_KEYS = 10
/** Typing goes on: not a call for each letter. */
const WAIT = 300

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
  let gone = false
  onCleanup(() => {
    gone = true
  })

  const read = async (list: readonly Scope[]) => {
    const { read, left } = chosen(list)
    await inTurns(read, async (scope) => {
      if (gone) return
      try {
        const keys = await state.keys(scope.name)
        if (!gone) setNames((all) => [...all, { scope: scope.name, keys }])
      } catch {
        left.push(scope)
      }
    })
    if (gone) return
    setSkipped(left)
    setReading(false)
  }
  let began = false
  createEffect(() => {
    const list = scopes()
    if (!list || began) return
    began = true
    void read(list)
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
    // What they were asked for begins with it.
    for (const { scope, keys } of [...(further()?.names ?? []), ...names()]) {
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
