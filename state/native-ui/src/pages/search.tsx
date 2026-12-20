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
import { clip, count, plural } from '../format'
import { loadScopes, scopes, scopesError, useLive } from '../live'
import { Failed } from '../ui'

/** Keys read at most: the names of a larger store do not fit a phone's memory. */
const MAX_KEYS = 50_000
const MAX_SCOPES = 300
const MAX_FOUND = 200

interface Hit {
  id: string
  scope: string
  /** null: the scope itself. */
  key: string | null
  title: string
  subtitle: string
  icon: string
}

export function SearchPage() {
  useLive()
  const page = usePage()
  const [text, setText] = createSignal('')
  const [names, setNames] = createSignal<readonly { scope: string; keys: string[] }[]>([])
  const [reading, setReading] = createSignal(true)
  const [skipped, setSkipped] = createSignal(0)
  const rows = createList<Hit>({ key: 'id' })
  let gone = false
  onCleanup(() => {
    gone = true
  })

  const read = async (list: readonly Scope[]) => {
    // The small ones first: more of the store's names fit.
    const queue = [...list].sort((a, b) => a.keys - b.keys)
    let total = 0
    let left = 0
    const next = async (): Promise<void> => {
      for (let scope = queue.shift(); scope && !gone; scope = queue.shift()) {
        const { name } = scope
        if (total + scope.keys > MAX_KEYS || names().length >= MAX_SCOPES) {
          left++
          continue
        }
        total += scope.keys
        try {
          const keys = await state.keys(name)
          if (!gone) setNames((all) => [...all, { scope: name, keys }])
        } catch {
          left++
        }
      }
    }
    await Promise.all([next(), next(), next(), next()])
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

  const found = createMemo(() => {
    const wanted = text().trim().toLowerCase()
    const hits: Hit[] = []
    let total = 0
    if (!wanted) return { hits, total }
    const add = (hit: Hit) => {
      total++
      if (hits.length < MAX_FOUND) hits.push(hit)
    }
    for (const scope of scopes() ?? []) {
      if (!scope.name.toLowerCase().includes(wanted)) continue
      const subtitle = plural(scope.keys, 'key')
      const title = clip(scope.name, 300)
      add({ id: JSON.stringify([scope.name]), scope: scope.name, key: null, title, subtitle, icon: 'database' })
    }
    for (const { scope, keys } of names()) {
      for (const key of keys) {
        if (!key.toLowerCase().includes(wanted)) continue
        const title = clip(key, 300)
        add({ id: JSON.stringify([scope, key]), scope, key, title, subtitle: clip(scope, 300), icon: 'key' })
      }
    }
    return { hits, total }
  })
  createEffect(() => rows.set(found().hits))

  const searched = () => {
    const keys = names().reduce((sum, scope) => sum + scope.keys.length, 0)
    const { total } = found()
    const what = `${plural(keys, 'key')} in ${plural(names().length, 'scope')}`
    const more = total > MAX_FOUND ? `The first ${count(MAX_FOUND)} of ${count(total)}. ` : ''
    const left = skipped() ? ` ${plural(skipped(), 'scope')} could not be read here: open one to search it.` : ''
    return `${more}${reading() ? 'Reading the names: ' : 'Searched '}${what}.${left}`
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
            {text().trim() ? (reading() ? 'Nothing yet' : 'No scope or key has that in its name') : ''}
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
