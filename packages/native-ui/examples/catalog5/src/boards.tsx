/** Two overviews, a card per piece: time, and data. Wide windows put the cards side by side. */
import {
  Card,
  Chart,
  Column,
  Countdown,
  Dial,
  Diff,
  Divider,
  Flow,
  HeatGrid,
  iii,
  type JSX,
  ListRow,
  Meter,
  Page,
  Row,
  Scroll,
  Sentence,
  Show,
  Slider,
  Stat,
  Switch,
  Text,
  Timeline,
  TimePicker,
  Treemap,
  ValueView,
} from '@iii-dev/native-ui'
import {
  DAY,
  DELETES,
  FLOW_COLUMNS,
  FLOW_LINKS,
  HOUR,
  hour,
  JOBS,
  lanes,
  MIN,
  midnight,
  next,
  ORDER,
  RUN_SECONDS,
  runTone,
  SCOPES,
  SECOND,
  STATUS_HUES,
  STATUSES,
  WRITES,
  week,
  weekRows,
  ZONE,
} from './acme'
import { useNow } from './shared'

function Piece(props: { title: string; children: JSX.Element }) {
  return (
    <Card weight={1} gap={12}>
      {props.children}
      <Text role="strong">{props.title}</Text>
    </Card>
  )
}

/** Cards two by two in a wide window, one under the other in a compact one. */
function Board(props: { title: string; pieces: [string, () => JSX.Element][] }) {
  const wide = () => iii.env.windowClass === 'wide'
  const pairs = props.pieces.flatMap((p, i) => (i % 2 ? [] : [[p, props.pieces[i + 1]]]))
  const draw = (p?: [string, () => JSX.Element]) => p && <Piece title={p[0]}>{p[1]()}</Piece>
  return (
    <Page title={props.title}>
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          {pairs.map(([a, b]) => (
            <Show
              when={wide()}
              fallback={
                <>
                  {draw(a)}
                  {draw(b)}
                </>
              }
            >
              <Row gap={12}>
                {draw(a)}
                {draw(b)}
              </Row>
            </Show>
          ))}
        </Column>
      </Scroll>
    </Page>
  )
}

export function TimeBoard() {
  const now = useNow()
  const today = midnight(now)
  return (
    <Board
      title="Time"
      pieces={[
        [
          'Countdown',
          () => (
            <Row gap={20} align="center">
              <Countdown
                testTag="tb-ring"
                kind="ring"
                from={now - 11 * MIN}
                until={now + 3 * MIN + 12 * SECOND}
                hue="blue"
              />
              <Column>
                <Countdown testTag="tb-digits" until={now + 3 * MIN + 12 * SECOND} role="display" />
                <Countdown testTag="tb-text" kind="text" until={now + 3 * MIN + 12 * SECOND} tone="muted" />
              </Column>
            </Row>
          ),
        ],
        [
          'Timeline',
          () => (
            <Timeline
              testTag="tb-timeline"
              dense
              from={today}
              to={today + DAY}
              now
              zone={ZONE}
              tracks={lanes(now, today, 1).slice(0, 5)}
            />
          ),
        ],
        [
          'Dial',
          () => (
            <Dial
              testTag="tb-dial"
              now
              zone={ZONE}
              size={160}
              marks={JOBS.flatMap((j) => j.minutes.map((m) => ({ id: `${j.id}@${m}`, minute: m, hue: j.hue })))}
            />
          ),
        ],
        [
          'Chart, a tone per bar',
          () => (
            <Chart
              testTag="tb-chart"
              kind="bar"
              height={120}
              series={RUN_SECONDS}
              hues={['blue']}
              tones={RUN_SECONDS.map((_, i) => runTone(i))}
              selected={17}
            />
          ),
        ],
        [
          'HeatGrid',
          () => (
            <HeatGrid
              testTag="tb-heatgrid"
              rows={weekRows(now).slice(0, 5)}
              columns={Array.from({ length: 24 }, (_, h) => hour(h).slice(0, 2))}
              cells={week(now).filter((c) => c.r < 5)}
            />
          ),
        ],
        [
          'Sentence',
          () => (
            <Sentence
              testTag="tb-sentence"
              role="display"
              active="days"
              onSelect={() => {}}
              parts={[
                'Every',
                { id: 'days', text: 'weekday' },
                'at',
                { id: 'time', text: '09:00' },
                'in',
                { id: 'zone', text: 'São Paulo' },
              ]}
            />
          ),
        ],
        ['TimePicker', () => <TimePicker testTag="tb-picker" value="09:00" step={5} onChange={() => {}} />],
        [
          'Slider',
          () => (
            <Slider
              testTag="tb-slider"
              value={3.6}
              max={6}
              marks={[0, 0.5, 1.4, 2.2, 4.6, 5.4]}
              label="Wed 11:30"
              onCommit={() => {}}
            />
          ),
        ],
        [
          'ListRow and Divider, with the time',
          () => (
            <Column>
              <ListRow
                testTag="tb-before"
                time={now - 11 * MIN}
                zone={ZONE}
                hue="blue"
                title="Sync inventory"
                subtitle="Passed in 1.2 s"
              />
              <Divider testTag="tb-now" now zone={ZONE} />
              <ListRow
                testTag="tb-after"
                time={next(now, 15 * HOUR)}
                zone={ZONE}
                hue="green"
                title="Back up Postgres"
                subtitle="In a while"
              />
            </Column>
          ),
        ],
      ]}
    />
  )
}

export function DataBoard() {
  const now = useNow()
  return (
    <Board
      title="Data"
      pieces={[
        [
          'ValueView',
          () => (
            <ValueView
              testTag="db-value"
              editable
              value={{ status: 'paid', total: 189.9, gift: true, paid_at: now }}
              hints={[
                { path: ['status'], options: ['pending', 'paid', 'shipped'] },
                { path: ['total'], decimals: 2 },
                { path: ['paid_at'], kind: 'time' },
              ]}
              onEdit={() => {}}
            />
          ),
        ],
        [
          'Diff',
          () => (
            <Column gap={12}>
              <Diff testTag="db-diff" before={{ status: 'pending' }} after={{ status: 'paid' }} />
              <Diff testTag="db-diff-block" kind="block" before={{ rollout: 10 }} after={{ rollout: 25 }} />
            </Column>
          ),
        ],
        ['ValueView, dense', () => <ValueView testTag="db-dense" dense value={ORDER(now)} />],
        ['Treemap', () => <Treemap testTag="db-treemap" height={180} hue="blue" items={SCOPES} />],
        [
          'Flow',
          () => (
            <Flow testTag="db-flow" columns={FLOW_COLUMNS} links={FLOW_LINKS} selected="s:orders" onSelect={() => {}} />
          ),
        ],
        [
          'Stat, with a control',
          () => (
            <Stat
              testTag="db-stat"
              label="feature-flags"
              value="checkout-v2"
              control={<Switch testTag="db-switch" checked onChange={() => {}} />}
              footer={<Slider testTag="db-share" value={25} label="25%" onCommit={() => {}} />}
            />
          ),
        ],
        [
          'Chart, opposed',
          () => (
            <Chart
              testTag="db-chart"
              kind="bar"
              stack="opposed"
              height={120}
              series={[WRITES, DELETES]}
              tones={['muted', 'danger']}
            />
          ),
        ],
        [
          'ListRow, a family',
          () => (
            <Column>
              <ListRow testTag="db-orders" title="orders" selected />
              <ListRow testTag="db-runs" title="console runs" expandable expanded onPress={() => {}} />
              <ListRow testTag="db-yesterday" title="Yesterday" depth={1} />
              <ListRow testTag="db-older" title="Older than 3 days" depth={1} />
            </Column>
          ),
        ],
        [
          'Meter, to tap',
          () => (
            <Meter
              testTag="db-meter"
              thickness={22}
              values={[121, 47, 38, 8]}
              labels={[...STATUSES]}
              hues={STATUSES.map((s) => STATUS_HUES[s])}
              legend
              selected={2}
              onSelect={() => {}}
            />
          ),
        ],
      ]}
    />
  )
}
