/**
 * A house with a roof that makes power. The sun and the house are drawn one
 * over the other, so the light between them is what is left. Turning a thing
 * on moves every number, and a sentence says when the car is ready.
 */
import {
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  Gauge,
  Icon,
  type IconName,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Slider,
  Switch,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

const HOURS = Array.from({ length: 24 }, (_, h) => `${String(h).padStart(2, '0')}:00`)
const NOW = 13
/** kW the roof makes, by the hour: a clear day in autumn. */
const SUN = HOURS.map((_, h) =>
  h < 6 || h > 19 ? 0 : Number((6.1 * Math.sin(((h - 6) / 13) * Math.PI) ** 1.4).toFixed(2)),
)
/** kW the house takes when nothing special is on. */
const HOUSE = [
  0.4, 0.3, 0.3, 0.3, 0.3, 0.5, 1.2, 1.9, 1.4, 0.8, 0.7, 0.8, 1.3, 0.9, 0.7, 0.7, 0.9, 1.6, 2.7, 3.1, 2.4, 1.7, 1.1,
  0.6,
]

const THINGS: { id: string; name: string; icon: IconName; kw: number }[] = [
  { id: 'oven', name: 'Oven', icon: 'flame', kw: 2.2 },
  { id: 'washer', name: 'Washing machine', icon: 'refresh-cw', kw: 0.9 },
  { id: 'heat', name: 'Heat pump', icon: 'thermometer', kw: 1.4 },
]
const CAR_KWH = 0.6
const CAR_KW = 2.4

const kw = (n: number) => n.toFixed(1)

function Root() {
  const [on, setOn] = createSignal<Record<string, boolean>>({ heat: true })
  const [target, setTarget] = createSignal(80)
  const [cloud, setCloud] = createSignal(0)
  onMount(() => {
    // A cloud goes by now and then.
    const timer = setInterval(() => setCloud(Math.random() * 0.5), 2000)
    onCleanup(() => clearInterval(timer))
  })
  const extra = createMemo(() => THINGS.reduce((n, t) => n + (on()[t.id] ? t.kw : 0), 0))
  const roof = () => SUN[NOW] - cloud()
  const house = () => HOUSE[NOW] + extra()
  const spare = () => roof() - house()
  const car = () => Math.max(0, Math.min(CAR_KW, spare()))
  const hours = createMemo(() => ((target() - 46) * CAR_KWH) / CAR_KW)
  const ready = () => {
    const at = NOW * 60 + 10 + Math.max(0, hours()) * 60
    return `${Math.floor(at / 60) % 24}:${String(Math.floor(at % 60)).padStart(2, '0')}`
  }

  return (
    <Page title="Home energy" subtitle="Sunny until four">
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['now', 'day', 'things', 'car']}
            layouts={[
              { rows: [{ each: ['now', 'day', 'things', 'car'], min: 300 }] },
              {
                from: 720,
                rows: [
                  {
                    cells: [
                      { w: 5, tiles: ['day'] },
                      { w: 3, tiles: ['now'] },
                    ],
                  },
                  { cells: [{ tiles: ['things'] }, { tiles: ['car'] }] },
                ],
              },
            ]}
          >
            <Card gap={4} tone={spare() < 0 ? 'attention' : 'success'}>
              <Icon name="sun" size={26} hue="amber" />
              <Text role="display" size={50}>{`${kw(Math.abs(spare()))} kW`}</Text>
              <Text tone="muted">{spare() < 0 ? 'bought from the street' : 'left over, right now'}</Text>
              <Column padding={[16, 0, 0, 0]}>
                <Meter
                  values={[Number(kw(HOUSE[NOW])), Number(kw(extra())), Number(kw(car()))]}
                  hues={['blue', 'purple', 'green']}
                  labels={['House', 'What you turned on', 'Car']}
                  max={Math.max(roof(), house())}
                  thickness={14}
                  legend
                />
              </Column>
            </Card>
            <Card gap={8}>
              <Text role="strong">The sun over the house</Text>
              <Chart
                kind="area"
                height={216}
                series={[
                  SUN,
                  HOUSE.map((v, h) => (h >= NOW - 1 && h <= NOW + 2 ? Number((v + extra()).toFixed(1)) : v)),
                ]}
                hues={['amber', 'blue']}
                labels={HOURS}
                legend={['Roof', 'House']}
                unit="kW"
                min={0}
                axes
                a11yLabel="What the roof makes and what the house takes, by the hour"
              />
            </Card>
            <Card gap={14}>
              <Text role="strong">Turn something on</Text>
              <For each={THINGS}>
                {(t) => (
                  <Row gap={12}>
                    <Icon name={t.icon} size={20} hue={on()[t.id] ? 'purple' : 'none'} />
                    <Column weight={1} gap={0}>
                      <Text>{t.name}</Text>
                      <Text role="small" tone="muted">{`${kw(t.kw)} kW`}</Text>
                    </Column>
                    <Switch
                      checked={!!on()[t.id]}
                      a11yLabel={t.name}
                      onChange={(checked) => setOn({ ...on(), [t.id]: checked })}
                    />
                  </Row>
                )}
              </For>
            </Card>
            <Card gap={12}>
              <Row gap={16}>
                <Gauge value={0.46} hue="green" size={84} />
                <Column weight={1} gap={2}>
                  <Text role="strong">{`The car has ${target()}% at ${ready()}`}</Text>
                  <Text role="small" tone={spare() < CAR_KW ? 'attention' : 'success'}>
                    {spare() < CAR_KW ? 'Part of it comes from the street' : 'All of it from the roof'}
                  </Text>
                </Column>
              </Row>
              <Slider
                value={target()}
                min={50}
                max={100}
                step={5}
                hue="green"
                label={`${target()}%`}
                marks={[80]}
                onChange={setTarget}
              />
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
