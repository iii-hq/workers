/**
 * A service dashboard: Stat tiles, a live Chart, a Gauge, a Meter and the
 * deploy Steps, fed by `useObserve` on a worker function that publishes a sample every 1.5 s.
 */
import {
  Card,
  Chart,
  Column,
  createSignal,
  defineApp,
  Gauge,
  Meter,
  Page,
  Row,
  Scroll,
  Stat,
  Steps,
  Text,
  Timestamp,
  useObserve,
} from '@iii-dev/native-ui'

interface Sample {
  at: number
  latency: number
  rps: number
  errors: number
  cpu: number
}

const WINDOW = 24

/** The history the page opens with, before the first live sample. */
function history(): Sample[] {
  const now = Date.now()
  return Array.from({ length: WINDOW }, (_, i) => ({
    at: now - (WINDOW - i) * 1500,
    latency: Math.round(180 + 50 * Math.sin(i / 2.3) * Math.cos(i / 5.1)),
    rps: Math.round(1200 + 250 * Math.sin(i / 3)),
    errors: Math.max(0, Math.round(3 + 3 * Math.sin(i / 1.7))),
    cpu: 0.55 + 0.3 * Math.sin(i / 4),
  }))
}

const thousands = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n))

function delta(now: number, before: number): [string, 'success' | 'danger' | 'secondary'] {
  if (!before) return ['', 'secondary']
  const pct = Math.round(((now - before) / before) * 100)
  return [`${pct > 0 ? '+' : ''}${pct}%`, pct > 0 ? 'danger' : pct < 0 ? 'success' : 'secondary']
}

function Root() {
  const [samples, setSamples] = createSignal<Sample[]>(history())
  useObserve<Sample>(
    'docs::metrics',
    () => ({}),
    (sample) => setSamples([...samples().slice(-(WINDOW - 1)), sample]),
  )
  const last = () => samples()[samples().length - 1]
  const first = () => samples()[0]
  const latency = () => samples().map((s) => s.latency)
  const change = () => delta(last().latency, first().latency)
  return (
    <Page title="Service health" subtitle="docs-api · production">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Row gap={6} align="center">
            <Text role="small" tone="muted">
              Updated
            </Text>
            <Timestamp at={last().at} style="relative" role="small" tone="muted" />
          </Row>
          <Row gap={12}>
            <Stat
              weight={1}
              label="p95 latency"
              value={String(last().latency)}
              unit="ms"
              icon="timer"
              hue="blue"
              delta={change()[0]}
              deltaTone={change()[1]}
              series={latency()}
            />
            <Stat
              weight={1}
              label="Throughput"
              value={thousands(last().rps)}
              unit="req/s"
              icon="activity"
              hue="teal"
              series={samples().map((s) => s.rps)}
              seriesKind="area"
            />
          </Row>
          <Card gap={8}>
            <Text role="strong">Latency</Text>
            <Chart
              height={150}
              series={latency()}
              labels={samples().map((_, i) => (i === WINDOW - 1 ? 'now' : `-${(WINDOW - 1 - i) * 1.5}s`))}
              thresholds={[{ value: 250, tone: 'danger', label: 'SLO' }]}
              axes
              unit="ms"
            />
          </Card>
          <Row gap={12} align="stretch">
            <Card weight={1} gap={8}>
              <Text role="strong">CPU</Text>
              <Row justify="center">
                <Gauge value={last().cpu} thresholds={[0.8, 0.95]} size={96} />
              </Row>
            </Card>
            <Stat
              weight={1}
              label="Errors"
              value={String(last().errors)}
              icon="triangle-alert"
              hue="rose"
              detail="in the last 1.5 s"
              series={samples().map((s) => s.errors)}
              seriesKind="bar"
            />
          </Row>
          <Card gap={8}>
            <Text role="strong">Disk</Text>
            <Meter values={[38, 21, 12]} labels={['Worktrees', 'Logs', 'Cache']} max={100} legend />
          </Card>
          <Card gap={8}>
            <Text role="strong">Deploy</Text>
            <Steps
              axis="horizontal"
              items={[
                { title: 'Build', state: 'done' },
                { title: 'Test', state: 'done' },
                { title: 'Canary', state: 'active', progress: 0.4 },
                { title: 'Rollout', state: 'pending' },
              ]}
            />
          </Card>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
