/**
 * A coffee shop on a Tuesday. Today is drawn over last Tuesday, the week is a
 * grid of hours to press, and the beans say which day they run out. Orders
 * come in while you look, and a computer lists the last ones.
 */
import {
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  HeatGrid,
  type Hue,
  Icon,
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
const HOURS = ['07', '08', '09', '10', '11', '12', '13', '14', '15', '16', '17']
/** Cups by the hour on a normal day. */
const SHAPE = [14, 38, 46, 27, 19, 31, 34, 22, 26, 18, 9]
const NOW = 6
const LAST = SHAPE.map((n, i) => Math.round(n * (0.9 + ((i * 7) % 5) / 20)))

const DRINKS: { name: string; hue: Hue; cups: number; price: number }[] = [
  { name: 'Flat white', hue: 'amber', cups: 74, price: 4.2 },
  { name: 'Espresso', hue: 'rose', cups: 51, price: 2.6 },
  { name: 'Iced latte', hue: 'blue', cups: 33, price: 4.9 },
  { name: 'Matcha', hue: 'green', cups: 21, price: 5.1 },
]
const BEANS = [
  { name: 'House blend', kilos: 4.2, of: 18, out: 'Thursday' },
  { name: 'Ethiopia', kilos: 9.5, of: 12, out: 'next week' },
  { name: 'Decaf', kilos: 2.8, of: 4, out: 'in 12 days' },
]

const cups = (day: number, hour: number) =>
  Math.round(SHAPE[hour] * (day > 4 ? 1.35 : 0.85 + ((day * 3 + hour) % 5) / 12) * (day > 4 && hour < 2 ? 0.3 : 1))
const BUSIEST = Math.max(...DAYS.flatMap((_, d) => HOURS.map((_, h) => cups(d, h))))

function Root() {
  const [sold, setSold] = createSignal(DRINKS.map((d) => d.cups))
  const [cell, setCell] = createSignal<readonly [number, number]>([5, 2])
  const [ordered, setOrdered] = createSignal(false)
  /** The last cups over the counter, the newest first. */
  const [last, setLast] = createSignal([0, 2, 0, 1, 3, 0, 1].map((which, i) => ({ no: 180 - i, which })))
  onMount(() => {
    const timer = setInterval(() => {
      const which = Math.floor(Math.random() ** 1.6 * DRINKS.length)
      setSold(sold().map((n, i) => (i === which ? n + 1 : n)))
      setLast([{ no: all() + 1, which }, ...last()].slice(0, 9))
    }, 1700)
    onCleanup(() => clearInterval(timer))
  })
  const all = createMemo(() => sold().reduce((a, b) => a + b, 0))
  const till = createMemo(() => sold().reduce((sum, n, i) => sum + n * DRINKS[i].price, 0))
  const today = createMemo(() => SHAPE.map((n, i) => (i < NOW ? Math.round(n * 1.12) : i === NOW ? all() - 151 : null)))

  /** A computer's window has the counter on one side, the day in the middle and the shelf on the other. */
  const large = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)

  const Small = () => (
    <Scroll weight={1}>
      <Column padding={16}>
        <Tiles
          ids={['till', 'day', 'drinks', 'week', 'beans']}
          layouts={[
            { rows: [{ each: ['till', 'day', 'drinks', 'week', 'beans'], min: 300 }] },
            {
              from: 720,
              rows: [
                { cells: [{ width: 260, tiles: ['till'] }, { tiles: ['day'] }] },
                {
                  cells: [
                    { w: 5, tiles: ['week'] },
                    { w: 4, tiles: ['drinks', 'beans'] },
                  ],
                },
              ],
            },
          ]}
        >
          <Card gap={2}>
            <Icon name="coffee" size={26} hue="amber" />
            <Text role="display" size={50}>{`$${Math.round(till())}`}</Text>
            <Text tone="muted">{`${all()} cups since seven`}</Text>
            <Row gap={6} padding={[14, 0, 0, 0]}>
              <Icon name="trending-up" size={16} tone="success" />
              <Text role="smallStrong" tone="success">
                12% over last Tuesday
              </Text>
            </Row>
          </Card>
          <Card gap={8}>
            <Text role="strong">Cups by the hour</Text>
            <Chart
              height={176}
              series={[today(), LAST]}
              hues={['amber', 'none']}
              tones={[null, 'faint']}
              labels={HOURS.map((h) => `${h}:00`)}
              legend={['Today', 'Last Tuesday']}
              min={0}
              axes
              a11yLabel="Cups by the hour, today and last Tuesday"
            />
          </Card>
          <Card gap={12}>
            <Text role="strong">What they drink</Text>
            <For each={DRINKS}>
              {(d, i) => (
                <Column gap={5}>
                  <Row justify="spaceBetween">
                    <Text role="small">{d.name}</Text>
                    <Text role="smallStrong">{String(sold()[i()])}</Text>
                  </Row>
                  <Meter values={[sold()[i()]]} hues={[d.hue]} labels={[d.name]} max={Math.max(...sold())} />
                </Column>
              )}
            </For>
          </Card>
          <Card gap={10}>
            <Row justify="spaceBetween">
              <Text role="strong">When it is full</Text>
              <Text role="small" tone="muted">
                {`${DAYS[cell()[0]]} ${HOURS[cell()[1]]}:00, ${cups(cell()[0], cell()[1])} cups`}
              </Text>
            </Row>
            <HeatGrid
              rows={DAYS}
              columns={HOURS}
              hue="amber"
              selected={cell()}
              onSelect={(r, c) => setCell([r, c])}
              cells={DAYS.flatMap((day, r) =>
                HOURS.map((hour, c) => ({
                  r,
                  c,
                  level: cups(r, c) / BUSIEST,
                  label: `${day} ${hour}:00, ${cups(r, c)} cups`,
                })),
              )}
            />
          </Card>
          <Card gap={12} tone={ordered() ? 'default' : 'attention'}>
            <Text role="strong">{ordered() ? 'More beans on the way' : 'House blend runs out on Thursday'}</Text>
            <For each={BEANS}>
              {(b, i) => (
                <Row gap={10}>
                  <Text role="small" width={92}>
                    {b.name}
                  </Text>
                  <Meter
                    weight={1}
                    values={i() === 0 && ordered() ? [b.kilos, 12] : [b.kilos]}
                    tones={[i() === 0 && !ordered() ? 'attention' : 'secondary', 'faint']}
                    labels={['In the shop', 'On the way']}
                    max={b.of}
                  />
                  <Text role="small" tone="muted" width={76} align="end">
                    {i() === 0 && ordered() ? 'tomorrow' : b.out}
                  </Text>
                </Row>
              )}
            </For>
            <Button
              small
              kind="primary"
              visible={!ordered()}
              onPress={() => {
                setOrdered(true)
                iii.ui.toast('12 kg of house blend, here tomorrow at 6')
              }}
            >
              Order 12 kg
            </Button>
          </Card>
        </Tiles>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={24} padding={16} align="stretch">
        <Column width={250} gap={0}>
          <Text role="display" size={80}>{`$${Math.round(till())}`}</Text>
          <Text tone="muted">{`${all()} cups since seven`}</Text>
          <Text role="smallStrong" tone="success" padding={[2, 0, 18, 0]}>
            12% over last Tuesday
          </Text>
          <For each={last()}>
            {(cup, i) => (
              <Column gap={0}>
                <Divider />
                <Row gap={10} height={44}>
                  <Icon name="coffee" size={18} hue={DRINKS[cup.which].hue} />
                  <Text weight={1} role={i() === 0 ? 'strong' : 'body'} tone={i() > 4 ? 'muted' : 'default'}>
                    {DRINKS[cup.which].name}
                  </Text>
                  <Text role="small" tone="muted">{`$${DRINKS[cup.which].price.toFixed(2)}`}</Text>
                </Row>
              </Column>
            )}
          </For>
        </Column>
        <Column weight={1} gap={20}>
          <Column weight={2} gap={8}>
            <Text role="strong">Cups by the hour</Text>
            <Chart
              weight={1}
              kind="area"
              series={[today(), LAST]}
              hues={['amber', 'none']}
              tones={[null, 'faint']}
              labels={HOURS.map((h) => `${h}:00`)}
              legend={['Today', 'Last Tuesday']}
              min={0}
              axes
              a11yLabel="Cups by the hour, today and last Tuesday"
            />
          </Column>
          <Column weight={3} gap={10}>
            <Row justify="spaceBetween">
              <Text role="strong">When it is full</Text>
              <Text role="small" tone="muted">
                {`${DAYS[cell()[0]]} ${HOURS[cell()[1]]}:00, ${cups(cell()[0], cell()[1])} cups`}
              </Text>
            </Row>
            <HeatGrid
              rows={DAYS}
              columns={HOURS}
              hue="amber"
              selected={cell()}
              onSelect={(r, c) => setCell([r, c])}
              cells={DAYS.flatMap((day, r) =>
                HOURS.map((hour, c) => ({
                  r,
                  c,
                  level: cups(r, c) / BUSIEST,
                  label: `${day} ${hour}:00, ${cups(r, c)} cups`,
                })),
              )}
            />
          </Column>
        </Column>
        <Column width={260} gap={20}>
          <Column weight={1} gap={8}>
            <Text role="strong">What they drink</Text>
            <Chart
              kind="bar"
              weight={1}
              series={sold()}
              hues={['amber']}
              highlight={0}
              values
              axes
              yLabels={false}
              a11yLabel="Cups of each drink"
            />
            <Row gap={0}>
              <For each={DRINKS}>
                {(d) => (
                  <Text role="small" tone="muted" weight={1} align="center" maxLines={1}>
                    {d.name}
                  </Text>
                )}
              </For>
            </Row>
          </Column>
          <Card gap={14} tone={ordered() ? 'default' : 'attention'}>
            <Text role="strong">{ordered() ? 'More beans on the way' : 'House blend runs out on Thursday'}</Text>
            <For each={BEANS}>
              {(b, i) => (
                <Column gap={5}>
                  <Row justify="spaceBetween">
                    <Text role="small">{b.name}</Text>
                    <Text role="small" tone="muted">
                      {i() === 0 && ordered() ? 'tomorrow' : b.out}
                    </Text>
                  </Row>
                  <Meter
                    values={i() === 0 && ordered() ? [b.kilos, 12] : [b.kilos]}
                    tones={[i() === 0 && !ordered() ? 'attention' : 'secondary', 'faint']}
                    labels={['In the shop', 'On the way']}
                    max={b.of}
                    thickness={12}
                  />
                </Column>
              )}
            </For>
            <Button
              kind="primary"
              visible={!ordered()}
              onPress={() => {
                setOrdered(true)
                iii.ui.toast('12 kg of house blend, here tomorrow at 6')
              }}
            >
              Order 12 kg
            </Button>
          </Card>
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Coffee shop" subtitle="Tuesday, 13:40">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
