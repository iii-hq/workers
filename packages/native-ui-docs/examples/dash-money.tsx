/**
 * One number: what can be spent today. Under it, why it is that one: what
 * comes in, the bills, and what is put aside, which a slider changes. The
 * month is a line of days, so a good week shows.
 */
import {
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  Icon,
  type IconName,
  Meter,
  Page,
  Row,
  Scroll,
  Slider,
  Spine,
  Text,
} from '@iii-dev/native-ui'

const PAY = 3200
const BILLS = 1480
const TODAY = 18
const DAYS = 30
const SPENT = [22, 41, 0, 63, 18, 25, 94, 12, 0, 37, 29, 44, 71, 8, 26, 0, 33]

const WHERE: { name: string; hue: Hue; icon: IconName; sum: number }[] = [
  { name: 'Food', hue: 'green', icon: 'coffee', sum: 231 },
  { name: 'Going out', hue: 'purple', icon: 'music', sum: 142 },
  { name: 'Home', hue: 'blue', icon: 'house', sum: 97 },
  { name: 'The rest', hue: 'amber', icon: 'star', sum: 53 },
]
const NEXT = [
  { on: 'Friday', what: 'Electricity', sum: 64 },
  { on: 'Dec 24', what: 'Presents, your own plan', sum: 150 },
  { on: 'Jan 1', what: 'Rent', sum: 980 },
]

function Root() {
  const [aside, setAside] = createSignal(500)
  const spent = SPENT.reduce((a, b) => a + b, 0)
  const left = createMemo(() => PAY - BILLS - aside() - spent)
  const today = createMemo(() => Math.max(0, Math.floor(left() / (DAYS - TODAY + 1))))

  return (
    <Page title="Money" subtitle="December, day 18">
      <Scroll weight={1}>
        <Column gap={22} padding={16}>
          <Column align="center" gap={0} padding={[20, 0, 4, 0]}>
            <Text tone="muted">You can spend</Text>
            <Text role="display" size={96} tone={today() < 20 ? 'attention' : 'default'}>{`$${today()}`}</Text>
            <Text tone="muted">{today() < 20 ? 'today. It is a tight one' : 'today, and the month still works'}</Text>
          </Column>

          <Card gap={14}>
            <Row justify="spaceBetween">
              <Text role="strong">Put aside</Text>
              <Text role="strong">{`$${aside()}`}</Text>
            </Row>
            <Slider value={aside()} min={0} max={1000} step={50} hue="teal" a11yLabel="Put aside" onChange={setAside} />
            <Meter
              values={[BILLS, aside(), spent, Math.max(0, left())]}
              hues={['blue', 'teal', 'purple', 'green']}
              labels={['Bills', 'Aside', 'Spent', 'Left']}
              max={PAY}
              thickness={18}
              legend
            />
          </Card>

          <Column gap={8}>
            <Text role="strong">Day by day</Text>
            <Chart
              kind="bar"
              height={110}
              series={SPENT}
              ahead={Array.from({ length: DAYS - TODAY + 1 }, () => today())}
              hues={['purple']}
              zeros
              axes
              yLabels={false}
              ticks={[
                { x: 0, label: '1' },
                { x: TODAY - 1, label: 'Today' },
                { x: DAYS - 1, label: '30' },
              ]}
              a11yLabel="Spent each day, and what is left for the days to come"
            />
          </Column>

          <Column gap={12}>
            <Text role="strong">Where it went</Text>
            <For each={WHERE}>
              {(w) => (
                <Row gap={12}>
                  <Icon name={w.icon} size={20} hue={w.hue} />
                  <Text width={76}>{w.name}</Text>
                  <Meter weight={1} values={[w.sum]} hues={[w.hue]} labels={[w.name]} max={WHERE[0].sum} />
                  <Text role="smallStrong" width={40} align="end">{`$${w.sum}`}</Text>
                </Row>
              )}
            </For>
          </Column>

          <Column gap={12}>
            <Text role="strong">What comes next</Text>
            <Spine items={NEXT.map((n) => ({ mark: 'due' as const, label: n.on }))}>
              <For each={NEXT}>
                {(n) => (
                  <Row justify="spaceBetween">
                    <Text>{n.what}</Text>
                    <Text tone="muted">{`$${n.sum}`}</Text>
                  </Row>
                )}
              </For>
            </Spine>
          </Column>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
