/**
 * Chart draws one or several series as a line, an area or bars, with axes,
 * dashed thresholds and a legend. A tap or a drag shows a readout; letting go is `onSelect(index)`.
 */
import {
  Chart,
  type ChartKind,
  Column,
  createSignal,
  defineApp,
  Page,
  Scroll,
  Segmented,
  Text,
} from '@iii-dev/native-ui'

const HOURS = ['00h', '02h', '04h', '06h', '08h', '10h', '12h', '14h', '16h', '18h', '20h', '22h']
const API = [182, 176, 170, 198, 240, 262, 231, 214, 205, 228, 196, 188]
const DB = [64, 60, 58, 71, 96, 118, 102, 88, 84, 95, 77, 70]
const KINDS: ChartKind[] = ['line', 'area', 'bar']

function Root() {
  const [kind, setKind] = createSignal(0)
  const [picked, setPicked] = createSignal<number | null>(null)
  return (
    <Page title="Chart">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Segmented options={KINDS} selected={kind()} onSelect={setKind} compact />
          <Chart
            testTag="latency-chart"
            kind={KINDS[kind()]}
            height={180}
            series={[API, DB]}
            legend={['api', 'db']}
            labels={HOURS}
            thresholds={[{ value: 250, tone: 'danger', label: 'SLO' }]}
            axes
            unit="ms"
            onSelect={setPicked}
          />
          <Text role="small" tone="muted">
            {picked() === null
              ? 'Drag across the chart, then let go'
              : `onSelect(${picked()}): ${HOURS[picked() ?? 0]}, api ${API[picked() ?? 0]} ms, db ${DB[picked() ?? 0]} ms`}
          </Text>
          <Text role="micro" tone="muted">
            One series, no axes, a gap (null)
          </Text>
          <Chart kind="area" height={64} series={[3, 4, 6, 5, null, null, 7, 8, 6, 9, 8, 11]} hues={['green']} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
