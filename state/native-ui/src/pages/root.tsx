/** The app's first page: pinned keys and scopes (board S1), or scopes, keys and a value side by side (S6). */

import {
  type Bound,
  Button,
  Chart,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  IconButton,
  iii,
  List,
  ListDetail,
  ListRow,
  on,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { groupScopes } from '../families'
import { count, plural } from '../format'
import { KeysList } from '../keys'
import { beat, feed, live, loadScopes, MAX_GROUPED, scopes, scopesError, useLive } from '../live'
import { Overview } from '../overview'
import { KeyPanel } from '../panel'
import { byActivity, type ScopeRow, scopeRows } from '../rows'
import { useScope } from '../scope'
import { Failed, Heading, Loading, Named, Nothing } from '../ui'

/** Rows move to the order of activity at most this often: not from under a finger. */
const REORDER = 10_000
/** Rows the list gets at a time. */
const PAGE = 300

/** The scopes as rows, families closed until opened. */
function useScopeRows(picked: () => string | null) {
  const rows = createList<ScopeRow>({ key: 'key' })
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set())
  const [shown, setShown] = createSignal(PAGE)
  const groups = createMemo(() => groupScopes((scopes() ?? []).slice(0, MAX_GROUPED)))
  const [order, setOrder] = createSignal(0)
  let ordered = 0
  createEffect(
    on(beat, () => {
      if (Date.now() - ordered < REORDER) return
      ordered = Date.now()
      setOrder((n) => n + 1)
    }),
  )
  const sorted = createMemo(() => {
    order()
    return byActivity(groups(), feed)
  })
  createEffect(() => {
    beat()
    rows.set(scopeRows(sorted(), feed, expanded(), picked(), shown()))
  })
  return {
    rows,
    more: () => rows.items().length >= shown() && setShown((n) => n + PAGE),
    toggle(id: string) {
      const next = new Set(expanded())
      if (!next.delete(id)) next.add(id)
      setExpanded(next)
    },
  }
}

const tally = () => scopes()?.reduce((sum, scope) => sum + scope.keys, 0) ?? 0

export function RootPage() {
  useLive()
  const wide = () => iii.env.windowClass === 'wide'
  const subtitle = () => {
    const list = scopes()
    const now = live() ? 'live' : iii.env.online ? 'not live' : 'offline'
    return list ? [plural(list.length, 'scope'), ...(wide() ? [plural(tally(), 'key')] : []), now].join(' · ') : now
  }
  const search = () => void iii.nav.push('search')
  const create = () => void iii.nav.push('new')
  return (
    <Page
      title="State"
      subtitle={subtitle()}
      actions={
        <Show
          when={wide()}
          fallback={
            <>
              <IconButton testTag="search" icon="search" label="Go to any key" onPress={search} />
              <IconButton testTag="new" icon="plus" label="New key" onPress={create} />
            </>
          }
        >
          <Button testTag="search" small kind="outline" icon="search" onPress={search}>
            Go to any key
          </Button>
          <Button testTag="new" small kind="outline" icon="plus" onPress={create}>
            New key
          </Button>
        </Show>
      }
    >
      <Show when={wide()} fallback={<CompactHome />}>
        <WideHome />
      </Show>
    </Page>
  )
}

function CompactHome() {
  const { rows, more, toggle } = useScopeRows(() => null)
  const order = createMemo(() => {
    beat()
    return feed.scopes().length ? 'Most active first' : ''
  })
  const press = (row: ScopeRow) => {
    if (row.scope === null) toggle(row.key)
    else void iii.nav.push('scope', { scope: row.scope })
  }
  return (
    <List
      testTag="scopes"
      weight={1}
      dividers
      source={rows}
      onRefresh={() => void loadScopes()}
      header={
        <Column>
          <Overview />
          <Column padding={[0, 16, 8, 16]}>
            <Heading title="SCOPES">
              <Text testTag="scopes-order" role="small" tone="secondary">
                {order()}
              </Text>
            </Heading>
          </Column>
        </Column>
      }
      templates={[
        (row: Bound<ScopeRow>) => (
          <ListRow
            title={row.title}
            subtitle={row.subtitle}
            depth={row.depth}
            expandable={row.family}
            expanded={row.expanded}
            chevron
            trailing={
              <Row gap={10} align="center">
                <Chart
                  visible={row.active}
                  kind="bar"
                  width={64}
                  height={24}
                  series={row.bars}
                  tones={['muted']}
                  live={row.live}
                  a11yLabel="Writes in the last minute"
                />
                <Timestamp at={row.at} style="short" role="small" tone="muted" />
              </Row>
            }
            onPress={press}
          />
        ),
      ]}
      empty={<NoScopes />}
      footer={<TooMany />}
      onEndReached={more}
    />
  )
}

function TooMany() {
  const all = () => scopes()?.length ?? 0
  return (
    <Show when={all() > MAX_GROUPED}>
      <Text testTag="too-many" role="small" tone="muted" align="center" padding={16}>
        {`Only the first ${count(MAX_GROUPED)} of ${count(all())} scopes are here. The search goes over them all.`}
      </Text>
    </Show>
  )
}

function NoScopes() {
  return (
    <Show
      when={scopes()}
      fallback={
        <Show when={scopesError()} fallback={<Loading />}>
          {(why) => <Failed what="The scopes could not be read" why={why()} retry={() => void loadScopes()} />}
        </Show>
      }
    >
      <EmptyState
        testTag="no-scopes"
        icon="database"
        title="Nothing is stored yet"
        description="A scope appears here when something writes its first key."
      />
    </Show>
  )
}

function WideHome() {
  const [scope, setScope] = createSignal<string | null>(null)
  const { rows, more, toggle } = useScopeRows(scope)
  return (
    <ListDetail
      weight={1}
      listTitle="Scopes"
      showDetail
      onDismiss={() => setScope(null)}
      list={
        <List
          testTag="scopes"
          weight={1}
          source={rows}
          onRefresh={() => void loadScopes()}
          header={
            <Column>
              <ListRow
                testTag="overview"
                icon="layout-dashboard"
                title="Overview"
                selected={scope() === null}
                onPress={() => setScope(null)}
              />
              <Divider />
            </Column>
          }
          templates={[
            (row: Bound<ScopeRow>) => (
              <ListRow
                title={row.title}
                depth={row.depth}
                expandable={row.family}
                expanded={row.expanded}
                selected={row.picked}
                trailing={<Text role="small" tone="muted" text={row.count} />}
                onPress={(item: ScopeRow) => (item.scope === null ? toggle(item.key) : setScope(item.scope))}
              />
            ),
          ]}
          empty={<NoScopes />}
          footer={<TooMany />}
          onEndReached={more}
        />
      }
      detail={
        <Column weight={1}>
          <Named
            name={scope()}
            fallback={
              <Scroll weight={1}>
                <Overview />
              </Scroll>
            }
          >
            {(name) => <ScopeColumns scope={name} />}
          </Named>
        </Column>
      }
    />
  )
}

/** A scope's keys, and the value of the one picked. */
function ScopeColumns(props: { scope: string }) {
  const data = useScope(props.scope)
  const [picked, setPicked] = createSignal<string | null>(null)
  return (
    <Row weight={1}>
      <Column width={320}>
        <Row align="center" gap={8} padding={[8, 8, 8, 16]}>
          <Text role="strong" weight={1} maxLines={1} overflow="middle">
            {props.scope || '(no name)'}
          </Text>
          <Text testTag="keys-total" role="small" tone="muted">
            {data.loaded() ? plural(data.total(), 'key') : ''}
          </Text>
          <IconButton
            testTag="open-scope"
            icon={data.table() ? 'table-2' : 'maximize-2'}
            label={data.table() ? 'Open as a table' : 'Open the scope'}
            onPress={() => void iii.nav.push('scope', { scope: props.scope })}
          />
        </Row>
        <Divider />
        <KeysList data={data} picked={picked()} open={setPicked} />
      </Column>
      <Divider vertical />
      <Column weight={1}>
        <Named
          name={picked()}
          fallback={<Nothing icon="braces" title="Pick a key" description="Its value shows here." />}
        >
          {(name) => <KeyPanel data={data} name={name} close={() => setPicked(null)} />}
        </Named>
      </Column>
    </Row>
  )
}
