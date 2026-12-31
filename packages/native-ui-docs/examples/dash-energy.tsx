/**
 * A house with a roof that makes power. The sun and the house are drawn one
 * over the other, so the light between them is what is left. Turning a thing
 * on moves every number, and a sentence says when the car is ready. A
 * computer draws the house: a window is lit while its thing is on.
 */
import {
  type Block,
  Blocks,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  Gauge,
  type Hue,
  Icon,
  type IconName,
  Index,
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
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

const WINDOWS: Hue[] = ['rose', 'blue', 'purple']
/** The house in squares, a letter each. */
const SCENE = [42, 17] as const
/** The largest square, up to 19, that fits so many of them in a room: 3 between small ones, 4 from 16 on. */
const sideFor = (room: number, many: number) => {
  const side = Math.min(19, Math.floor((room - (many - 1) * 4) / many))
  return side >= 16 ? side : Math.max(6, Math.min(15, Math.floor((room - (many - 1) * 3) / many)))
}

function Root() {
  const [on, setOn] = createSignal<Record<string, boolean>>({ heat: true })
  const [target, setTarget] = createSignal(80)
  const [cloud, setCloud] = createSignal(0)
  const [hour, setHour] = createSignal(NOW)
  onMount(() => {
    // A cloud goes by now and then.
    const timer = setInterval(() => setCloud(Math.random() * 0.5), 2000)
    onCleanup(() => clearInterval(timer))
  })
  const extra = createMemo(() => THINGS.reduce((n, t) => n + (on()[t.id] ? t.kw : 0), 0))
  const roof = () => Math.max(0, SUN[hour()] - (hour() === NOW ? cloud() : 0))
  const house = () => HOUSE[hour()] + extra()
  const spare = () => roof() - house()
  const car = () => Math.max(0, Math.min(CAR_KW, spare()))
  const hours = createMemo(() => ((target() - 46) * CAR_KWH) / CAR_KW)
  const ready = () => {
    const at = hour() * 60 + 10 + Math.max(0, hours()) * 60
    return `${Math.floor(at / 60) % 24}:${String(Math.floor(at % 60)).padStart(2, '0')}`
  }

  /** A computer's window has room for the house itself. */
  const large = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const side = () => Math.min(sideFor(iii.env.width - 384, SCENE[0]), sideFor(tall() * 0.54, SCENE[1]))
  const [beat, setBeat] = createSignal(0)
  onMount(() => {
    const timer = setInterval(() => setBeat((n) => n + 1), 350)
    onCleanup(() => clearInterval(timer))
  })
  const scene = createMemo(() => {
    const rows: Block[][] = Array.from({ length: SCENE[1] }, () =>
      Array.from({ length: SCENE[0] }, () => ({ state: 'todo' as const })),
    )
    const put = (x: number, y: number, wide: number, high: number, block: Block) => {
      for (let j = y; j < y + high; j++) for (let i = x; i < x + wide; i++) if (rows[j]?.[i]) rows[j][i] = block
    }
    const h = hour()
    if (h > 5 && h < 20) {
      // The sun goes over the house from one side to the other.
      const way = (h - 6) / 13
      put(1 + Math.round(way * 37), Math.round((1 - Math.sin(way * Math.PI)) * 10), 3, 3, {
        state: 'done',
        hue: 'amber',
      })
    } else {
      put(34, 1, 2, 3, { state: 'review' })
      for (const [x, y] of [
        [4, 2],
        [9, 5],
        [21, 1],
        [29, 4],
        [39, 6],
      ])
        put(x, y, 1, 1, { state: 'review' })
    }
    put(0, 15, 42, 2, { state: 'review', hue: 'green' })
    // The roof, with the panels on it as bright as what they make.
    for (let i = 0; i < 6; i++) put(18 - i * 2, 3 + i, 2 + i * 4, 1, { state: 'done' })
    const shine: Block =
      roof() > 3 ? { state: 'done', hue: 'amber' } : { state: 'review', hue: roof() > 0.4 ? 'amber' : 'none' }
    for (let i = 1; i < 6; i++) put(19 - i * 2, 3 + i, i * 2 - 1, 1, shine)
    put(10, 9, 18, 6, { state: 'past' })
    // A window for each thing: it is lit while that is on.
    THINGS.forEach((t, i) => {
      put(12 + i * 5, 10, 3, 3, on()[t.id] ? { state: 'done', hue: WINDOWS[i], label: t.name } : { state: 'review' })
    })
    // The street's pole on the left, the car on the right, and what runs between them and the house.
    put(3, 5, 1, 10, { state: 'done' })
    put(1, 6, 5, 1, { state: 'done' })
    const buys = spare() < 0
    for (let x = 4; x < 10; x++)
      put(
        x,
        8,
        1,
        1,
        (buys ? x - beat() : x + beat()) % 3 === 0 && (buys || spare() > car())
          ? { state: 'done', hue: buys ? 'rose' : 'green' }
          : { state: 'review' },
      )
    for (let x = 28; x < 32; x++)
      put(x, 14, 1, 1, (x - beat()) % 3 === 0 && car() > 0 ? { state: 'done', hue: 'green' } : { state: 'review' })
    put(34, 10, 4, 1, { state: 'done' })
    put(33, 11, 1, 1, { state: 'done' })
    put(34, 11, 4, 1, { state: 'review', hue: 'blue' })
    put(38, 11, 1, 1, { state: 'done' })
    for (let x = 32; x < 41; x++) put(x, 12, 1, 2, { state: x < 32 + 9 * 0.46 ? 'done' : 'review', hue: 'green' })
    put(33, 14, 2, 1, { state: 'done' })
    put(38, 14, 2, 1, { state: 'done' })
    return rows
  })

  const Small = () => (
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
                values={[Number(kw(HOUSE[hour()])), Number(kw(extra())), Number(kw(car()))]}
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
              series={[SUN, HOUSE.map((v, h) => (h >= NOW - 1 && h <= NOW + 2 ? Number((v + extra()).toFixed(1)) : v))]}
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={20} padding={16} align="stretch">
        <Column weight={1} gap={16}>
          <Column gap={side() >= 16 ? 4 : 3} align="center">
            <Index each={scene()}>
              {(row) => (
                <Row>
                  <Blocks size="square" side={side()} label="A row of the picture" items={row()} />
                </Row>
              )}
            </Index>
          </Column>
          <Row justify="spaceBetween">
            <Text role="strong">{hour() === NOW ? 'Now, a little after one' : `At ${HOURS[hour()]}`}</Text>
            <Text role="small" tone="muted">
              Press an hour to see it
            </Text>
          </Row>
          <Chart
            kind="area"
            weight={1}
            series={[SUN, HOUSE.map((v, h) => (h >= NOW - 1 && h <= NOW + 2 ? Number((v + extra()).toFixed(1)) : v))]}
            hues={['amber', 'blue']}
            labels={HOURS}
            legend={['Roof', 'House']}
            unit="kW"
            min={0}
            axes
            selected={hour()}
            onSelect={setHour}
            a11yLabel="What the roof makes and what the house takes, by the hour"
          />
        </Column>
        <Card width={316} gap={14}>
          <Column gap={0}>
            <Text role="display" size={64} tone={spare() < 0 ? 'attention' : 'success'}>
              {`${kw(Math.abs(spare()))} kW`}
            </Text>
            <Text tone="muted">{spare() < 0 ? 'bought from the street' : 'left over'}</Text>
          </Column>
          <Meter
            values={[Number(kw(HOUSE[hour()])), Number(kw(extra())), Number(kw(car()))]}
            hues={['blue', 'purple', 'green']}
            labels={['House', 'Turned on', 'Car']}
            max={Math.max(roof(), house(), 0.1)}
            thickness={18}
            legend
          />
          <Divider />
          <For each={THINGS}>
            {(t, i) => (
              <Row gap={12}>
                <Icon name={t.icon} size={22} hue={on()[t.id] ? WINDOWS[i()] : 'none'} />
                <Text weight={1}>{t.name}</Text>
                <Text role="small" tone="muted">{`${kw(t.kw)} kW`}</Text>
                <Switch
                  checked={!!on()[t.id]}
                  a11yLabel={t.name}
                  onChange={(checked) => setOn({ ...on(), [t.id]: checked })}
                />
              </Row>
            )}
          </For>
          <Divider />
          <For
            each={[
              { name: 'Made today', kwh: 27.4 },
              { name: 'Bought', kwh: 3.1 },
              { name: 'Sold', kwh: 9.8 },
            ]}
          >
            {(n) => (
              <Row justify="spaceBetween">
                <Text tone="muted">{n.name}</Text>
                <Text role="strong">{`${n.kwh} kWh`}</Text>
              </Row>
            )}
          </For>
          <Column weight={1} />
          <Divider />
          <Row gap={16}>
            <Gauge value={0.46} hue="green" size={76} />
            <Column weight={1} gap={2}>
              <Text role="strong">{`${target()}% at ${ready()}`}</Text>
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
            a11yLabel="How full the car should be"
            onChange={setTarget}
          />
        </Card>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Home energy" subtitle="Sunny until four">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
