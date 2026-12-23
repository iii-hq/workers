/** Every change as it happens (board S2): how much, by second, and what each one was. */

import {
  Avatar,
  type Bound,
  Button,
  Chart,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Diff,
  EmptyState,
  For,
  IconButton,
  iii,
  List,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import { type ChangeType, MAX_ROWS, rateText } from '../feed'
import { count, plural } from '../format'
import { beat, beatSoon, feed, live, useLive } from '../live'
import { go } from '../nav'
import { type ChangeRow, changeRows } from '../rows'

/** Scopes offered as a filter: those listed, the most active first. */
const MAX_CHIPS = 20

/** The kinds of change the header's filter shows, as its menu says them. */
const KINDS: readonly { type: ChangeType | null; label: string }[] = [
  { type: null, label: 'Every change' },
  { type: 'updated', label: 'Only updates' },
  { type: 'created', label: 'Only new keys' },
  { type: 'deleted', label: 'Only deletions' },
]

export function LivePage() {
  useLive()
  const asked = usePage().params.scope
  const [scope, setScope] = createSignal<string | null>(typeof asked === 'string' ? asked : null)
  const [kind, setKind] = createSignal<ChangeType | null>(null)
  const rows = createList<ChangeRow>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    beat()
    const only = kind()
    const list = feed.list(scope())
    rows.set(
      changeRows(only ? list.filter((row) => row.type === only) : list, feed, iii.env.windowClass === 'wide' ? 80 : 20),
    )
  })
  let anchor: NodeRef | undefined
  const filter = async () => {
    const at = await iii.ui.actionMenu(anchor ?? null, {
      title: 'Show',
      actions: KINDS.map(({ type, label }) => (type === kind() ? { label, checked: true } : { label })),
    })
    if (at >= 0) setKind(KINDS[at].type)
  }
  const minute = createMemo(() => {
    beat()
    return feed.minute()
  })
  const rate = createMemo(() => {
    beat()
    return rateText(feed.rate(Date.now()))
  })
  const paused = createMemo(() => {
    beat()
    return feed.paused
  })
  const waiting = createMemo(() => {
    beat()
    return feed.waiting(scope(), kind())
  })
  /** Something is listed or held: there is no first write to wait for. */
  const heard = createMemo(() => {
    beat()
    return feed.list().length > 0 || feed.waiting() > 0
  })
  const dropped = createMemo(() => {
    beat()
    return feed.dropped
  })
  const scopes = createMemo(
    () => {
      beat()
      const active = feed.listedScopes().slice(0, MAX_CHIPS)
      const mine = scope()
      return mine !== null && !active.includes(mine) ? [mine, ...active] : active
    },
    [],
    { equals: (a, b) => a.length === b.length && a.every((name, i) => name === b[i]) },
  )
  const open = (row: ChangeRow) => go('key', { scope: row.scope, key: row.name })
  return (
    <Page
      title="Live"
      subtitle={
        live()
          ? kind()
            ? KINDS.find((k) => k.type === kind())?.label
            : 'Every change, as it happens'
          : 'Not listening right now'
      }
      actions={
        <IconButton
          ref={(node) => (anchor = node)}
          testTag="live-filter"
          icon="list-filter"
          label="Filter"
          active={kind() !== null}
          onPress={() => void filter()}
        />
      }
    >
      <Column gap={12} padding={[16, 16, 8, 16]}>
        <Row align="center" justify="spaceBetween" gap={12}>
          <Show
            when={minute()}
            fallback={
              <Show when={!heard()} fallback={<Column weight={1} />}>
                <Text testTag="live-rate" role="body" tone="secondary" weight={1}>
                  Waiting for the first write
                </Text>
              </Show>
            }
          >
            <Row align="end" gap={8} weight={1}>
              <Text testTag="live-rate" role="display" maxLines={1}>
                {rate().value}
              </Text>
              <Text role="body" tone="secondary" weight={1} maxLines={1}>
                {rate().unit}
              </Text>
            </Row>
          </Show>
          <Button
            testTag="pause"
            kind={paused() ? 'primary' : 'outline'}
            onPress={() => {
              if (feed.paused) feed.resume()
              else feed.pause()
              beatSoon()
            }}
          >
            {paused() ? (waiting() ? `Resume, ${count(waiting())} new` : 'Resume') : 'Pause'}
          </Button>
        </Row>
        <Show when={minute()}>
          {(now) => (
            <Chart
              testTag="live-chart"
              kind="bar"
              height={96}
              stack="opposed"
              series={[now().updated, now().created, now().deleted]}
              tones={['muted', 'success', 'danger']}
              legend={['Updated', 'Created', 'Deleted']}
              live={{ at: now().at, every: 1000 }}
            />
          )}
        </Show>
      </Column>
      <Show when={scopes().length}>
        <Scroll axis="horizontal" gap={8} padding={[4, 16, 12, 16]}>
          <Chip testTag="scope-all" selected={scope() === null} onPress={() => setScope(null)}>
            All
          </Chip>
          <For each={scopes()}>
            {(name) => (
              <Chip testTag="scope-chip" selected={scope() === name} onPress={() => setScope(name)}>
                {name || '(no name)'}
              </Chip>
            )}
          </For>
        </Scroll>
      </Show>
      <List
        testTag="changes"
        weight={1}
        dividers
        source={rows}
        templates={[
          (row: Bound<ChangeRow>) => (
            <Column gap={2} padding={[4, 0, 10, 0]}>
              <ListRow
                title={row.shown}
                a11yLabel={row.title}
                padding={[0, 16]}
                leading={
                  <>
                    <Avatar name="" icon={row.icon} hue={row.hue} shape="rounded" size={28} />
                    <Text role="body" tone="muted" maxLines={1} text={row.where} />
                  </>
                }
                trailing={<Timestamp at={row.at} style="short" role="codeSmall" tone="muted" />}
                onPress={open}
              />
              <Column gap={2} padding={[0, 16, 0, 56]}>
                <Diff testTag="change" before={row.before} after={row.after} />
                <Text role="small" tone="muted" visible={row.hasMore} text={row.more} />
                <Text
                  role="small"
                  tone="secondary"
                  visible={row.hasWriter}
                  maxLines={1}
                  overflow="middle"
                  text={row.writer}
                />
              </Column>
            </Column>
          ),
          (row: Bound<ChangeRow>) => (
            <Text testTag="away" role="small" tone="muted" align="center" padding={12} text={row.title} />
          ),
        ]}
        empty={
          <EmptyState
            testTag="live-empty"
            icon="activity"
            title={minute() ? 'No changes here yet' : 'Nothing has changed yet'}
            description="It shows what is written from now on. What happened before is not kept anywhere."
          />
        }
        footer={
          <Show when={dropped()}>
            <Text testTag="live-dropped" role="small" tone="muted" align="center" padding={16}>
              {`It keeps the last ${count(MAX_ROWS)}. ${plural(dropped(), 'older change')} ${dropped() === 1 ? 'is' : 'are'} no longer here.`}
            </Text>
          </Show>
        }
      />
    </Page>
  )
}
