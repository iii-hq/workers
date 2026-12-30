/**
 * One number: what can be spent today. Under it, why it is that one: what
 * comes in, the bills, and what is put aside, which a slider changes. The
 * month is a line of days, so a good week shows; a larger window hangs it on
 * the wall as a calendar.
 */
import {
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  type Hue,
  Icon,
  type IconName,
  iii,
  Meter,
  Page,
  Row,
  Scroll,
  Show,
  Slider,
  Spine,
  Text,
} from '@iii-dev/native-ui'

const PAY = 3200
const BILLS = 1480
const TODAY = 18
const DAYS = 31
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

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat']
const MOST = Math.max(...SPENT)
/** What is due, by its day of the month. */
const DUE: Record<number, string> = { 20: 'Electricity', 24: 'Presents', 27: 'Phone', 31: 'Dinner' }

function Root() {
  const [aside, setAside] = createSignal(500)
  const spent = SPENT.reduce((a, b) => a + b, 0)
  const left = createMemo(() => PAY - BILLS - aside() - spent)
  const today = createMemo(() => Math.max(0, Math.floor(left() / (DAYS - TODAY + 1))))

  /** A computer's window has room for the month on the wall. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const weeks = Array.from({ length: 5 }, (_, w) => Array.from({ length: 7 }, (_, d) => w * 7 + d + 1))

  const Small = () => (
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
              { x: DAYS - 1, label: '31' },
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={24} padding={16} align="stretch">
        <Column width={roomy() ? 280 : 220} gap={16}>
          <Column gap={0}>
            <Text tone="muted">You can spend</Text>
            <Text role="display" size={roomy() ? 124 : 96} tone={today() < 20 ? 'attention' : 'default'}>
              {`$${today()}`}
            </Text>
            <Text tone="muted">{today() < 20 ? 'today. It is a tight one' : 'today, and the month still works'}</Text>
          </Column>
          <Column gap={4}>
            <Row justify="spaceBetween">
              <Text role="strong">Put aside</Text>
              <Text role="strong">{`$${aside()}`}</Text>
            </Row>
            <Slider value={aside()} min={0} max={1000} step={50} hue="teal" a11yLabel="Put aside" onChange={setAside} />
          </Column>
          <Meter
            values={[BILLS, aside(), spent, Math.max(0, left())]}
            hues={['blue', 'teal', 'purple', 'green']}
            labels={['Bills', 'Aside', 'Spent', 'Left']}
            max={PAY}
            thickness={26}
            legend
          />
          <Column weight={1} gap={6}>
            <Text role="small" tone="muted">
              What is left, day by day
            </Text>
            <Chart
              kind="area"
              weight={1}
              min={0}
              hues={['green']}
              series={SPENT.map((_, i) => PAY - BILLS - aside() - SPENT.slice(0, i + 1).reduce((a, b) => a + b, 0))}
              ahead={[Array.from({ length: DAYS - SPENT.length }, (_, i) => Math.max(0, left() - today() * (i + 1)))]}
              ticks={[
                { x: 0, label: '1' },
                { x: SPENT.length - 1, label: 'Today' },
                { x: DAYS - 1, label: '31' },
              ]}
              a11yLabel="What is left at the end of each day"
            />
          </Column>
          <Divider />
          <For each={WHERE}>
            {(w) => (
              <Row gap={12}>
                <Icon name={w.icon} size={20} hue={w.hue} />
                <Text weight={1}>{w.name}</Text>
                <Text role="strong">{`$${w.sum}`}</Text>
              </Row>
            )}
          </For>
        </Column>
        <Column weight={1} gap={8}>
          <Row gap={8}>
            <For each={WEEKDAYS}>
              {(day) => (
                <Text role="small" tone="muted" weight={1} padding={[0, 0, 0, 10]}>
                  {day}
                </Text>
              )}
            </For>
          </Row>
          <For each={weeks}>
            {(week) => (
              <Row weight={1} gap={8} align="stretch">
                <For each={week}>
                  {(day) => (
                    <Show when={day <= DAYS} fallback={<Column weight={1} padding={11} />}>
                      <Card
                        weight={1}
                        gap={0}
                        padding={10}
                        tone={day === TODAY ? 'accent' : 'default'}
                        selected={day === TODAY}
                      >
                        <Row justify="spaceBetween">
                          <Text role="small" tone={day === TODAY ? 'default' : 'muted'}>
                            {String(day)}
                          </Text>
                        </Row>
                        <Column weight={1} />
                        <Text role="small" tone="attention" maxLines={1} visible={!!DUE[day]}>
                          {DUE[day] ?? ''}
                        </Text>
                        <Text role={day <= TODAY ? 'heading' : 'body'} tone={day <= TODAY ? 'default' : 'muted'}>
                          {`$${day < TODAY ? SPENT[day - 1] : today()}`}
                        </Text>
                        <Meter
                          values={[day < TODAY ? SPENT[day - 1] : today()]}
                          hues={['purple']}
                          tones={day >= TODAY ? ['faint'] : undefined}
                          labels={['Spent']}
                          max={MOST}
                          thickness={6}
                        />
                      </Card>
                    </Show>
                  )}
                </For>
              </Row>
            )}
          </For>
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Money" subtitle="December, day 18">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
