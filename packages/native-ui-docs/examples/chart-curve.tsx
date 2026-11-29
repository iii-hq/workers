/**
 * Chart.curve (catalogue 4): smooth, the default, joins the points with a
 * monotone curve that never overshoots them; straight joins them with
 * segments. An area fades from its line down to the plot's bottom, fainter
 * when there are several, and every line is drawn over every fill.
 */
import {
  Chart,
  Column,
  type Curve,
  createSignal,
  defineApp,
  Page,
  Row,
  Scroll,
  Segmented,
  Text,
} from '@iii-dev/native-ui'

const CURVES: Curve[] = ['smooth', 'straight']
const QUEUE = [12, 12, 13, 31, 30, 30, 8, 9, 22, 24, 24, 41]
const API = [182, 176, 170, 198, 240, 262, 231, 214, 205, 228, 196, 188]
const DB = [64, 60, 58, 71, 96, 118, 102, 88, 84, 95, 77, 70]

function Root() {
  const [curve, setCurve] = createSignal(0)
  return (
    <Page title="Curves">
      <Scroll weight={1}>
        <Column gap={12} padding={16}>
          <Segmented options={CURVES} selected={curve()} onSelect={setCurve} compact />
          <Chart kind="line" height={140} series={QUEUE} hues={['purple']} curve={CURVES[curve()]} axes />
          <Text role="micro" tone="muted">
            The same area, smooth (the default) and straight
          </Text>
          <Row gap={12}>
            <Chart weight={1} kind="area" height={96} series={QUEUE} hues={['teal']} />
            <Chart weight={1} kind="area" height={96} series={QUEUE} hues={['teal']} curve="straight" />
          </Row>
          <Text role="micro" tone="muted">
            Two areas: each fill fainter, both lines over both fills
          </Text>
          <Chart kind="area" height={120} series={[API, DB]} legend={['api', 'db']} unit="ms" />
          <Text role="micro" tone="muted">
            A gap (null) breaks the curve; a lone point is a dot
          </Text>
          <Chart kind="line" height={64} series={[3, 4, 6, 5, null, 7, null, 8, 6, 9, 8, 11]} hues={['green']} />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 4, pages: { root: Root } })
