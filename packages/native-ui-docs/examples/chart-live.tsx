/**
 * What catalogue 5 added to bar charts: a `tones` entry per bar (or per
 * series), a `selected` bar, `stack="opposed"` (the first series up, the
 * others down) and `live` buckets that move on with the host's clock.
 */
import { Chart, Column, createSignal, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const RUNS = [2.1, 2.3, 2.2, 2.4, 2.1, 2.2, 3.2, 4.1, 5.0, 5.9, 2.2, 12.4, 2.3, 2.1, 2.2, 2.4]
const WRITTEN = [8, 12, 9, 14, 11, 18, 7, 9, 13, 10, 16, 12]
const DELETED = [0, 2, 0, 1, 0, 4, 0, 0, 3, 0, 1, 0]

function Root() {
  const [run, setRun] = createSignal<number | null>(11)
  // A worker sends the counts per 10 s and when the last stretch began; the host moves them on.
  const [live, setLive] = createSignal({ series: WRITTEN, at: Date.now() - 3000 })
  return (
    <Page title="Bar charts, catalogue 5">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">{`The last runs, in seconds: a tone each, run ${run() ?? '-'} picked`}</Text>
          <Chart
            kind="bar"
            height={110}
            unit="s"
            series={RUNS}
            tones={RUNS.map((s) => (s > 10 ? 'danger' : s > 3 ? 'warning' : null))}
            selected={run()}
            onSelect={setRun}
          />
          <Text role="micro" tone="muted">
            Written above, deleted below
          </Text>
          <Chart
            kind="bar"
            stack="opposed"
            height={120}
            series={[WRITTEN, DELETED]}
            hues={['blue', 'rose']}
            legend={['Written', 'Deleted']}
          />
          <Text role="micro" tone="muted">
            Live: a bar per 10 seconds, without a timer in the script
          </Text>
          <Chart
            kind="bar"
            height={110}
            axes
            series={live().series}
            live={{ at: live().at, every: 10_000 }}
            onSelect={() =>
              setLive((l) => ({ ...l, series: [...l.series.slice(0, -1), (l.series[l.series.length - 1] ?? 0) + 1] }))
            }
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 5, pages: { root: Root } })
