/** What catalogue 5 added to Chart, Stat, ListRow, Divider and Meter, and the pieces inside a List template. */
import {
  type Bound,
  Button,
  Card,
  Chart,
  Column,
  Countdown,
  createList,
  createSignal,
  Diff,
  Divider,
  For,
  type Hue,
  type JsonValue,
  List,
  ListRow,
  Meter,
  Page,
  Row,
  Show,
  Slider,
  Stat,
  Switch,
  Text,
} from '@iii-dev/native-ui'
import {
  DELETES,
  EXPIRED,
  HOUR,
  MIN,
  midnight,
  noise,
  pick,
  RUN_SECONDS,
  runTone,
  SECOND,
  STATUS_HUES,
  STATUSES,
  WRITES,
  ZONE,
} from './acme'
import { Section, Sheet, useNow } from './shared'

export function ChartPage() {
  const now = useNow()
  const [run, setRun] = createSignal<number | null>(17)
  const [last, setLast] = createSignal('none')
  const every = 10 * SECOND
  // What a worker would do on a write: the series up to now, its last point the stretch now is in.
  const write = (keys: number) =>
    setLive(({ series, at }) => {
      const gone = Math.min(series.length, Math.max(0, Math.floor((Date.now() - at) / every)))
      const all = [...series.slice(gone), ...Array.from({ length: gone }, () => 0)]
      all[all.length - 1] += keys
      return { series: all, at: at + Math.max(0, Math.floor((Date.now() - at) / every)) * every }
    })
  const [live, setLive] = createSignal({ series: WRITES, at: now - 3 * SECOND })
  return (
    <Sheet title="Chart bars" tag="ch" last={last()}>
      <Section title="THE LAST 24 RUNS, A TONE EACH, ONE PICKED">
        <Chart
          testTag="ch-runs"
          kind="bar"
          height={110}
          unit="s"
          series={RUN_SECONDS}
          hues={['blue']}
          tones={RUN_SECONDS.map((_, i) => runTone(i))}
          selected={run()}
          onSelect={(i) => {
            setRun(i)
            setLast(`run ${i}: ${RUN_SECONDS[i]} s`)
          }}
        />
      </Section>
      <Section title="WRITTEN ABOVE, DELETED AND EXPIRED BELOW">
        <Chart
          testTag="ch-opposed"
          kind="bar"
          stack="opposed"
          height={140}
          series={[WRITES, DELETES, EXPIRED]}
          hues={['blue', 'rose', 'amber']}
          legend={['Written', 'Deleted', 'Expired']}
        />
      </Section>
      <Section title="LIVE: EVERY 10 SECONDS, WITHOUT THE SCRIPT">
        <Chart
          testTag="ch-live"
          kind="bar"
          height={110}
          axes
          unit="writes"
          series={live().series}
          live={{ at: live().at, every }}
          onSelect={(i) => setLast(`live ${i}`)}
        />
        <Button testTag="ch-write" kind="outline" onPress={() => write(5)}>
          Write five keys
        </Button>
      </Section>
      <Section title="LIVE AND OPPOSED, A TONE PER SERIES, NO AXES">
        <Chart
          testTag="ch-live-opposed"
          kind="bar"
          stack="opposed"
          height={90}
          series={[WRITES, DELETES]}
          tones={['muted', 'danger']}
          live={{ at: now, every }}
        />
      </Section>
      <Section title="NOTHING HAPPENED">
        <Chart
          testTag="ch-empty"
          kind="bar"
          stack="opposed"
          height={60}
          series={[WRITES.map(() => 0), WRITES.map(() => 0)]}
        />
      </Section>
    </Sheet>
  )
}

export function StatPage() {
  const [on, setOn] = createSignal(true)
  const [share, setShare] = createSignal(25)
  const [shown, setShown] = createSignal(25)
  const [last, setLast] = createSignal('none')
  return (
    <Sheet title="Stat with a control" tag="st" last={last()}>
      <Stat
        testTag="st-flag"
        label="feature-flags"
        value="checkout-v2"
        control={<Switch testTag="st-switch" checked={on()} onChange={setOn} />}
        footer={
          <Row gap={12} align="center">
            <Slider
              testTag="st-slider"
              weight={1}
              a11yLabel="Share of people"
              value={shown()}
              step={5}
              enabled={on()}
              onChange={setShown}
              onCommit={setShare}
            />
            <Text testTag="st-share" role="code">{`${shown()}%`}</Text>
          </Row>
        }
        onPress={() => setLast('opened checkout-v2')}
      />
      <Row gap={12}>
        <Stat
          testTag="st-control-only"
          weight={1}
          label="retries"
          value="3"
          control={
            <Button testTag="st-more" kind="outline" onPress={() => setLast(`one more, saved ${share()}`)}>
              +1
            </Button>
          }
        />
        <Stat
          testTag="st-footer-chart"
          weight={1}
          label="signups-today"
          value="128"
          detail="of 200"
          series={WRITES}
          chart="backdrop"
          hue="blue"
          footer={<Meter testTag="st-meter" values={[128]} max={200} hues={['blue']} />}
        />
      </Row>
    </Sheet>
  )
}

const FAMILIES = [
  { id: 'orders', title: 'orders', count: '214', hue: 'blue' as Hue, kids: [] },
  {
    id: 'console-runs',
    title: 'console runs',
    count: '36 scopes',
    kids: [
      { id: 'yesterday', title: 'Yesterday', count: '5' },
      { id: 'older', title: 'Older than 3 days, kept until the retention of the project says otherwise', count: '29' },
    ],
  },
  { id: 'sessions', title: 'sessions', count: '1,204', hue: 'green' as Hue, kids: [] },
]

export function RowsPage() {
  const now = useNow()
  const today = midnight(now)
  const [open, setOpen] = createSignal(true)
  const [last, setLast] = createSignal('none')
  return (
    <Sheet title="Rows" tag="rw" last={last()}>
      <Section title="BEFORE AND AFTER NOW">
        <Column>
          <ListRow
            testTag="rw-sync"
            time={now - 11 * MIN}
            zone={ZONE}
            hue="blue"
            title="Sync inventory"
            subtitle="Passed in 1.2 s"
            onPress={() => setLast('sync-inventory')}
          />
          <ListRow
            testTag="rw-plain"
            time={now - 4 * MIN}
            zone={ZONE}
            title="Charge the cards"
            subtitle="No hue: the title lines up"
          />
          <Divider testTag="rw-now" now zone={ZONE} />
          <ListRow
            testTag="rw-backup"
            time={today + 15 * HOUR}
            zone={ZONE}
            timeTone="warning"
            hue="green"
            title="Back up Postgres"
            subtitle="Starts with Clean old sessions"
          />
          <ListRow
            testTag="rw-clean"
            time={today + 15 * HOUR}
            zone={ZONE}
            timeTone="warning"
            hue="purple"
            title="Clean old sessions"
          />
        </Column>
      </Section>
      <Section title="A FAMILY THAT OPENS">
        <Column>
          <For each={FAMILIES}>
            {(f) => (
              <>
                <ListRow
                  testTag={`rw-${f.id}`}
                  title={f.title}
                  hue={f.hue}
                  expandable={f.kids.length > 0}
                  expanded={f.kids.length > 0 && open()}
                  trailing={
                    <Text role="small" tone="muted">
                      {f.count}
                    </Text>
                  }
                  onPress={() => (f.kids.length ? setOpen((v) => !v) : setLast(f.id))}
                />
                <Show when={f.kids.length > 0 && open()}>
                  <For each={f.kids}>
                    {(k) => (
                      <ListRow
                        testTag={`rw-${k.id}`}
                        depth={1}
                        title={k.title}
                        trailing={
                          <Text role="small" tone="muted">
                            {k.count}
                          </Text>
                        }
                        onPress={() => setLast(k.id)}
                      />
                    )}
                  </For>
                </Show>
              </>
            )}
          </For>
        </Column>
      </Section>
    </Sheet>
  )
}

const COUNTS = [121, 47, 38, 8]

export function MeterPage() {
  const [part, setPart] = createSignal<number | null>(2)
  const text = () => {
    const i = part()
    return i === null ? 'all 214' : `${STATUSES[i]} ${COUNTS[i]} of 214`
  }
  return (
    <Sheet title="Meter" tag="mt" last={text()}>
      <Section title="A TAP FILTERS, ANOTHER TAKES IT OFF">
        <Meter
          testTag="mt-status"
          thickness={22}
          values={COUNTS}
          labels={[...STATUSES]}
          hues={STATUSES.map((s) => STATUS_HUES[s])}
          legend
          selected={part()}
          onSelect={(i) => setPart((p) => (p === i ? null : i))}
        />
      </Section>
      <Section title="THIN, A SEGMENT OF ONE IN A THOUSAND">
        <Meter
          testTag="mt-thin"
          values={[999, 1]}
          labels={['ok', 'failed']}
          hues={['green', 'rose']}
          onSelect={() => {}}
        />
      </Section>
      <Section title="TO READ, ONE SELECTED">
        <Meter testTag="mt-read" values={COUNTS} selected={0} />
      </Section>
    </Sheet>
  )
}

// ── A feed: the pieces in a List template ───────────────────────────────────

interface Change {
  id: number
  at: number
  key: string
  hue: Hue
  /** When the key expires, or null. */
  until: number | null
  before?: JsonValue
  after?: JsonValue
}

const change = (id: number, at: number): Change => {
  const key = pick(['orders/order_1042', 'sessions/sess_84f2', 'flags/checkout-v2'], id)
  const kind = id % 5
  const before = { status: pick(STATUSES, id), rollout: Math.round(noise(id) * 100), by: 'orders-api' }
  return {
    id,
    at,
    key,
    hue: kind === 0 ? 'green' : kind === 1 ? 'rose' : 'blue',
    until: key.startsWith('sessions') ? at + 30 * MIN : null,
    ...(kind === 0 ? {} : { before }),
    ...(kind === 1 ? {} : { after: { ...before, rollout: Math.round(noise(id + 1) * 100) } }),
  }
}

export function FeedPage() {
  const now = useNow()
  const feed = createList<Change>({
    key: 'id',
    items: Array.from({ length: 40 }, (_, i) => change(40 - i, now - i * 47 * SECOND)),
  })
  const [next, setNext] = createSignal(41)
  return (
    <Page title="A feed" subtitle={`${feed.items().length} changes`}>
      <List
        testTag="fd-list"
        weight={1}
        source={feed}
        header={
          <Row padding={16}>
            <Button
              testTag="fd-add"
              kind="outline"
              onPress={() => {
                feed.splice(0, 0, change(next(), now))
                setNext((n) => n + 1)
              }}
            >
              Change a key
            </Button>
          </Row>
        }
        templates={[
          (row: Bound<Change>) => (
            <Card testTag="fd-card">
              <ListRow testTag="fd-row" title={row.key} time={row.at} zone={ZONE} hue={row.hue} />
              <Diff testTag="fd-diff" before={row.before} after={row.after} />
              <Countdown
                testTag="fd-expires"
                kind="text"
                role="small"
                tone="muted"
                until={row.until}
                onEnd={(c: Change) => void feed.remove(c.id)}
              />
            </Card>
          ),
        ]}
      />
    </Page>
  )
}
