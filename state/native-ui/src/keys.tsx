/** A scope's keys, one line each, with what each holds. */

import {
  type Bound,
  Button,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  List,
  ListRow,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
  Timestamp,
} from '@iii-dev/native-ui'
import { type Search, useSearch } from './find'
import { count, plural } from './format'
import { beat, feed } from './live'
import { type KeyRow, keyRows } from './rows'
import type { ScopeData } from './scope'
import { Failed, Loading } from './ui'

/** A scope with fewer keys than this is read at a glance. */
const SEARCH_FROM = 12
/** Rows the list gets at a time: it asks for more as the person reaches the end. */
const PAGE = 200

export function KeysList(props: { data: ScopeData; picked: string | null; open: (key: string) => void }) {
  const rows = createList<KeyRow>({ key: 'key' })
  const [text, setText] = createSignal('')
  const [shown, setShown] = createSignal(PAGE)
  const search = useSearch(props.data, text)
  const { found } = search
  /** When each key last changed, as far as was seen. */
  const seen = createMemo(() => {
    beat()
    const at = new Map<string, number>()
    for (const row of feed.recent(props.data.scope)) if (!at.has(row.key)) at.set(row.key, row.at)
    return at
  })
  /**
   * Nothing moves while the list is open: a key heard changing says when in
   * its place. The keys created meanwhile come first, the latest first (the
   * place of a key that grows, read the greatest first).
   */
  const since = Date.now()
  const created = createMemo(() => {
    beat()
    const at = new Map<string, number>()
    for (const row of feed.recent(props.data.scope))
      if (row.type === 'created' && row.at >= since && !at.has(row.key)) at.set(row.key, row.at)
    return at
  })
  const ordered = createMemo(() => {
    const fresh = created()
    const list = found()
    if (!fresh.size) return list
    const top = list.filter((entry) => fresh.has(entry.key))
    top.sort((a, b) => (fresh.get(b.key) ?? 0) - (fresh.get(a.key) ?? 0))
    return [...top, ...list.filter((entry) => !fresh.has(entry.key))]
  })
  createEffect(() =>
    rows.set(
      keyRows(ordered().slice(0, shown()), (key) => seen().get(key) ?? null, props.picked, props.data.neighbours()),
    ),
  )
  const more = () => {
    if (shown() < ordered().length) setShown((n) => n + PAGE)
    else props.data.more()
  }
  const type = (next: string) => {
    setText(next)
    setShown(PAGE)
  }
  return (
    <Show
      when={props.data.loaded()}
      fallback={
        <Show when={props.data.error()} fallback={<Loading />}>
          {(why) => <Failed what="The keys could not be read" why={why()} retry={props.data.retry} />}
        </Show>
      }
    >
      <Column weight={1}>
        <Show when={text() || props.data.total() >= SEARCH_FROM}>
          <Column padding={[8, 16]}>
            <TextField
              testTag="keys-search"
              value={text()}
              placeholder="Key or value"
              leadingIcon="search"
              keyboard="search"
              clearable
              onChange={type}
            />
          </Column>
        </Show>
        <List
          testTag="keys"
          weight={1}
          dividers
          source={rows}
          onEndReached={more}
          templates={[
            (row: Bound<KeyRow>) => (
              <ListRow
                title={row.title}
                subtitle={row.preview}
                padding={[0, 16]}
                selected={row.picked}
                trailing={<Timestamp at={row.at} style="short" role="small" tone="success" />}
                onPress={(item: KeyRow) => props.open(item.key)}
              />
            ),
          ]}
          empty={
            <Text testTag="keys-none" role="small" tone="muted" align="center" padding={24}>
              {!search.asked()
                ? 'It has no keys'
                : search.sure()
                  ? `No key or value with \u201c${text()}\u201d`
                  : props.data.loading()
                    ? 'Nothing yet'
                    : `Nothing with \u201c${text()}\u201d in what was searched`}
            </Text>
          }
          footer={<Rest data={props.data} search={search} count />}
        />
      </Column>
    </Show>
  )
}

/** How much of the scope is here, and what a search left out: never silent about what is not. `count`: how many it found. */
export function Rest(props: { data: ScopeData; search: Search; count?: boolean }) {
  const line = () => {
    const { data, search } = props
    const read = data.entries().length
    if (data.error())
      return `${data.old() ? 'It' : 'The rest'} could not be read${data.old() ? ' again' : ''}. ${data.error()}`
    if (search.asked()) {
      const found = search.found().length
      const of = data.complete() ? `${count(found)} of ${plural(read, 'key')}` : `${count(found)} found`
      return data.loading() ? '' : [props.count ? of : '', search.missed()].filter(Boolean).join('. ')
    }
    if (data.full()) {
      return `Only the first ${count(read)} of ${plural(data.total(), 'key')} are here. The search finds the others by how their key begins.`
    }
    return data.complete() || data.loading() ? '' : `${count(read)} of ${plural(data.total(), 'key')}`
  }
  return (
    <Column align="center" gap={8} padding={16}>
      <Show when={props.data.loading()}>
        <Spinner />
      </Show>
      <Text testTag="rest" role="small" tone="muted" align="center" visible={line() !== ''}>
        {line()}
      </Text>
      <Show when={props.data.error()}>
        <Row>
          <Button testTag="rest-retry" small onPress={props.data.retry}>
            Try again
          </Button>
        </Row>
      </Show>
    </Column>
  )
}
