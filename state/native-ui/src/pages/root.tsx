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
  untrack,
} from '@iii-dev/native-ui'
import { count, plural } from '../format'
import { KeysList } from '../keys'
import { beat, feed, groups, live, loadScopes, MAX_GROUPED, scopes, scopesError, stale, useLive } from '../live'
import { go, returns } from '../nav'
import { Overview } from '../overview'
import { KeyPanel } from '../panel'
import { byActivity, type ScopeRow, scopeRows } from '../rows'
import { useScope } from '../scope'
import { Failed, Heading, Loading, Named, Nothing } from '../ui'

/** Rows the list gets at a time. */
const PAGE = 300

/** The scopes as rows, families closed until opened. */
function useScopeRows(picked: () => string | null) {
  const rows = createList<ScopeRow>({ key: 'key' })
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set())
  const [shown, setShown] = createSignal(PAGE)
  // The order is taken when the page opens and each time the person comes back
  // to it, never under a finger or the pointer: while it is open a scope keeps
  // its place, a new one goes at the end, and counts and times change in place.
  const [order, setOrder] = createSignal(0)
  createEffect(on(returns, () => setOrder((n) => n + 1), { defer: true }))
  createEffect(
    on(
      () => iii.env.visible,
      (shown) => shown && setOrder((n) => n + 1),
      { defer: true },
    ),
  )
  let places: Map<string, number> | null = null
  let taken = -1
  /** The order taken was the most active first. */
  let byChanges = false
  const sorted = createMemo(() => {
    const all = groups()
    const now = order()
    if (places === null || taken !== now || (places.size === 0 && all.length)) {
      const list = untrack(() => byActivity(all, feed))
      places = new Map(list.map((group, i) => [group.id, i]))
      taken = now
      byChanges = untrack(() => feed.scopes().length > 0)
      return list
    }
    const at = places
    const known = all.filter((group) => at.has(group.id))
    known.sort((a, b) => (at.get(a.id) ?? 0) - (at.get(b.id) ?? 0))
    return [...known, ...all.filter((group) => !at.has(group.id))]
  })
  createEffect(() => {
    beat()
    rows.set(scopeRows(sorted(), feed, expanded(), picked(), shown()))
  })
  return {
    rows,
    /** The order on screen is the most active first. */
    ranked: () => {
      sorted()
      return byChanges
    },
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
    const now = stale() ?? (scopesError() ? 'not live' : live() ? 'live' : 'not live')
    return list ? [plural(list.length, 'scope'), ...(wide() ? [plural(tally(), 'key')] : []), now].join(' · ') : now
  }
  const search = () => go('search')
  const create = () => go('new')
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
  const { rows, more, toggle, ranked } = useScopeRows(() => null)
  const order = () => (ranked() ? 'Most active first' : '')
  const press = (row: ScopeRow) => {
    if (row.scope === null) toggle(row.key)
    else go('scope', { scope: row.scope })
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
            padding={[0, 16]}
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
            onPress={() => go('scope', { scope: props.scope })}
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
