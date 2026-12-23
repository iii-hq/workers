/**
 * What catalogue 5 added to older types: a Chart with a tone per bar and one
 * picked, an opposed one, a live one an observed event feeds; a Stat with a
 * control and a footer; ListRows of a schedule around the line of the
 * present, and of a tree; a Meter whose segments filter.
 */
import {
  Chart,
  Column,
  createSignal,
  Divider,
  defineApp,
  iii,
  ListRow,
  Meter,
  Page,
  Scroll,
  Show,
  Slider,
  Stat,
  Switch,
  Text,
} from '@iii-dev/native-ui'

const NOW = Date.UTC(2026, 11, 18, 14, 26)
const MIN = 60_000
const ZONE = 'America/Sao_Paulo'

function Root() {
  const [run, setRun] = createSignal<number>()
  const [moment, setMoment] = createSignal<number>()
  const [calls, setCalls] = createSignal({ series: [3, 5, 4, 8, 2], at: NOW - 10_000 })
  const [on, setOn] = createSignal(true)
  const [share, setShare] = createSignal(25)
  const [kind, setKind] = createSignal<number | null>(null)
  const [open, setOpen] = createSignal(false)
  iii.on('demo::on-calls', {}, (c) => setCalls(c as { series: number[]; at: number }))
  return (
    <Page title="Variants">
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Chart
            testTag="runs"
            kind="bar"
            series={[1.2, 1.4, 1.1, 9.8, 1.3]}
            unit="s"
            tones={['muted', 'muted', 'muted', 'danger', 'muted']}
            selected={run()}
            onSelect={setRun}
          />
          <Chart
            testTag="changes"
            kind="bar"
            stack="opposed"
            series={[
              [4, 6, 2],
              [1, 0, 3],
              [0, 2, 1],
            ]}
            hues={['blue', 'amber', 'rose']}
            tones={[null, null, [null, 'danger', null]]}
            legend={['Written', 'Expired', 'Deleted']}
          />
          <Chart
            testTag="live"
            kind="bar"
            series={calls().series}
            live={{ at: calls().at, every: 10_000 }}
            axes
            unit="writes"
            onSelect={setMoment}
          />
          <Stat
            testTag="sampling"
            label="Sampling"
            value={`${share()}%`}
            control={<Switch testTag="sampling-on" checked={on()} onChange={setOn} />}
            footer={<Slider testTag="sampling-share" value={share()} step={5} enabled={on()} onCommit={setShare} />}
          />
          <Column>
            <ListRow testTag="before" time={NOW - 26 * MIN} zone={ZONE} hue="blue" title="nightly-report" />
            <Divider testTag="now" now zone={ZONE} />
            <ListRow testTag="after" time={NOW + 34 * MIN} zone={ZONE} timeTone="warning" title="backup" />
          </Column>
          <Column>
            <ListRow testTag="folder" title="orders" expandable expanded={open()} onPress={() => setOpen((v) => !v)} />
            <Show when={open()}>
              <ListRow testTag="leaf" title="order_1042" depth={1} hue="green" />
            </Show>
          </Column>
          <Meter
            testTag="kinds"
            values={[96, 12, 4]}
            labels={['Writes', 'Deletes', 'Expired']}
            hues={['blue', 'rose', 'amber']}
            legend
            selected={kind()}
            onSelect={(i) => setKind((k) => (k === i ? null : i))}
          />
          <Text testTag="last">{`${run() ?? '-'} ${kind() ?? '-'} ${moment() ?? '-'}`}</Text>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
