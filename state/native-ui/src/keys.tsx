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
import { count, plural } from './format'
import { beat, feed } from './live'
import { type KeyRow, keyRows } from './rows'
import type { ScopeData } from './scope'
import { finds } from './shape'
import { Failed, Loading } from './ui'

/** A scope with fewer keys than this is read at a glance. */
const SEARCH_FROM = 12
/** Rows the list gets at a time: it asks for more as the person reaches the end. */
const PAGE = 200

export function KeysList(props: { data: ScopeData; picked: string | null; open: (key: string) => void }) {
  const rows = createList<KeyRow>({ key: 'key' })
  const [text, setText] = createSignal('')
  const [shown, setShown] = createSignal(PAGE)
  const found = createMemo(() => props.data.entries().filter((entry) => finds(entry, text())))
  /** When each key last changed, as far as was seen. */
  const seen = createMemo(() => {
    beat()
    const at = new Map<string, number>()
    for (const row of feed.recent(props.data.scope)) if (!at.has(row.key)) at.set(row.key, row.at)
    return at
  })
  createEffect(() => rows.set(keyRows(found().slice(0, shown()), (key) => seen().get(key) ?? null, props.picked)))
  const more = () => {
    if (shown() < found().length) setShown((n) => n + PAGE)
    else props.data.more()
  }
  const search = (next: string) => {
    setText(next)
    setShown(PAGE)
    if (next.trim()) props.data.all()
  }
  return (
    <Show
      when={props.data.loaded()}
      fallback={
        <Show when={props.data.error()} fallback={<Loading />}>
          {(why) => <Failed what="The keys could not be read" why={why()} retry={props.data.reload} />}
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
              onChange={search}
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
                selected={row.picked}
                trailing={<Timestamp at={row.at} style="short" role="small" tone="success" />}
                onPress={(item: KeyRow) => props.open(item.key)}
              />
            ),
          ]}
          empty={
            <Text testTag="keys-none" role="small" tone="muted" align="center" padding={24}>
              {text() ? `No key or value with \u201c${text()}\u201d` : 'It has no keys'}
            </Text>
          }
          footer={<Rest data={props.data} found={text().trim() ? found().length : null} />}
        />
      </Column>
    </Show>
  )
}

/** How much of the scope is here: never silent about what is not. */
export function Rest(props: { data: ScopeData; found: number | null }) {
  const line = () => {
    const { data } = props
    const read = data.entries().length
    if (data.error()) return `The rest could not be read. ${data.error()}`
    if (data.full()) {
      return `Only the first ${count(read)} of ${plural(data.total(), 'key')} are here. The search finds any key by name.`
    }
    if (data.complete()) return props.found === null ? '' : `${count(props.found)} of ${plural(read, 'key')}`
    return data.loading() ? '' : `${count(read)} of ${plural(data.total(), 'key')}`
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
          <Button
            testTag="rest-retry"
            small
            onPress={() => (props.data.complete() ? props.data.reload() : props.data.more())}
          >
            Try again
          </Button>
        </Row>
      </Show>
    </Column>
  )
}
