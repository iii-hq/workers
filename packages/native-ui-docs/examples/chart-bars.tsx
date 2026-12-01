/**
 * Bar charts: bars of several series stand side by side; `hues` picks their
 * colors, `min` and `max` fix the range, and `labels` name the bars.
 */
import { Chart, Column, createSignal, defineApp, Page, Scroll, Text } from '@iii-dev/native-ui'

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const RUNS = [42, 58, 51, 66, 73, 21, 18]
const FAILED = [3, 7, 2, 9, 4, 1, 0]

function Root() {
  const [day, setDay] = createSignal<number | null>(null)
  return (
    <Page title="Bar charts">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Text role="micro" tone="muted">
            Runs per day
          </Text>
          <Chart kind="bar" height={140} series={RUNS} hues={['purple']} labels={DAYS} axes onSelect={setDay} />
          <Text role="small" tone="muted">
            {day() === null
              ? 'Tap a bar'
              : `${DAYS[day() ?? 0]}: ${RUNS[day() ?? 0]} runs, ${FAILED[day() ?? 0]} failed`}
          </Text>
          <Text role="micro" tone="muted">
            Two series side by side
          </Text>
          <Chart
            kind="bar"
            height={140}
            series={[RUNS, FAILED]}
            hues={['blue', 'rose']}
            legend={['runs', 'failed']}
            labels={DAYS}
            axes
          />
          <Text role="micro" tone="muted">
            A fixed range: min 0, max 100 (percent)
          </Text>
          <Chart
            kind="bar"
            height={100}
            series={[62, 71, 55, 88, 93, 40, 35]}
            hues={['teal']}
            labels={DAYS}
            min={0}
            max={100}
            unit="%"
            thresholds={[{ value: 90, tone: 'warning', label: '90%' }]}
            axes
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 3, pages: { root: Root } })
