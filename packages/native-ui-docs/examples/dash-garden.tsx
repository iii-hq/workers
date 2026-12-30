/**
 * The plants of a flat, the thirstiest first. Each says how wet its soil is
 * and when it wants water; one of them had too much. Watering fills the arc,
 * and the plant goes to the end of the line. A larger window draws each one,
 * its leaves and the water in its pot.
 */
import {
  type Block,
  Blocks,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  Gauge,
  type Hue,
  Icon,
  Index,
  iii,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

interface Plant {
  id: string
  name: string
  where: string
  hue: Hue
  /** How wet the soil is, 0 to 1, and how wet it likes it. */
  wet: number
  likes: [number, number]
  /** How much it dries in a day. */
  dries: number
}

const PLANTS: Plant[] = [
  { id: 'basil', name: 'Basil', where: 'Kitchen window', hue: 'green', wet: 0.12, likes: [0.4, 0.8], dries: 0.17 },
  { id: 'monstera', name: 'Monstera', where: 'By the sofa', hue: 'teal', wet: 0.44, likes: [0.3, 0.7], dries: 0.06 },
  { id: 'cactus', name: 'Cactus', where: 'Desk', hue: 'amber', wet: 0.71, likes: [0.05, 0.3], dries: 0.05 },
  { id: 'fern', name: 'Fern', where: 'Bathroom', hue: 'blue', wet: 0.58, likes: [0.5, 0.9], dries: 0.11 },
  { id: 'orchid', name: 'Orchid', where: 'Bedroom', hue: 'rose', wet: 0.39, likes: [0.25, 0.6], dries: 0.04 },
  { id: 'lemon', name: 'Lemon tree', where: 'Balcony', hue: 'purple', wet: 0.52, likes: [0.35, 0.75], dries: 0.09 },
]

const daysLeft = (p: Plant) => Math.max(0, Math.floor((p.wet - p.likes[0]) / p.dries))
const thirsty = (p: Plant) => p.wet < p.likes[0]
const drowned = (p: Plant) => p.wet > p.likes[1]

function says(p: Plant): string {
  if (thirsty(p)) return 'Water me'
  if (drowned(p)) return 'Too much, wait'
  const days = daysLeft(p)
  return days === 0 ? 'Later today' : days === 1 ? 'Tomorrow' : `In ${days} days`
}

/** Each plant in its pot, a letter a square: Leaf, Flower, Trunk, Pot, Water. */
const DRAWN: Record<string, { flower: Hue; rows: string[] }> = {
  basil: {
    flower: 'green',
    rows: [
      '...LLLLL...',
      '..LLLLLLL..',
      '.LLL.L.LLL.',
      '.LLLLLLLLL.',
      '..LLL.LLL..',
      '...LLLLL...',
      '.....T.....',
      '.....T.....',
    ],
  },
  monstera: {
    flower: 'teal',
    rows: [
      '..LLL.LLL..',
      '.LLLL.LLLL.',
      '.LL.L.L.LL.',
      '..LLL.LLL..',
      '....LTL....',
      '.LLL.T.LL..',
      '.LLL.T.LLL.',
      '.....T.....',
    ],
  },
  cactus: {
    flower: 'rose',
    rows: [
      '....FF.....',
      '....LLL....',
      '.L..LLL....',
      '.L..LLL..L.',
      '.LL.LLL..L.',
      '..LLLLL..L.',
      '....LLLLLL.',
      '....LLL....',
    ],
  },
  fern: {
    flower: 'green',
    rows: [
      'L...L.L...L',
      '.L..L.L..L.',
      '..L.L.L.L..',
      'L..LLLLL..L',
      '.LL.LLL.LL.',
      '...LLLLL...',
      '....LLL....',
      '.....L.....',
    ],
  },
  orchid: {
    flower: 'rose',
    rows: [
      '...FF......',
      '..FFFF.FF..',
      '...FFTFFFF.',
      '.....T.FF..',
      '......T....',
      '......T....',
      '..LL..T.LL.',
      '...LLLTLL..',
    ],
  },
  lemon: {
    flower: 'amber',
    rows: [
      '...LLLLL...',
      '..LLFLLLL..',
      '.LLLLLLFLL.',
      '.LFLLLLLLL.',
      '..LLLLFLL..',
      '...LLLLL...',
      '.....T.....',
      '.....T.....',
    ],
  },
}
const POT = ['..PPPPPPP..', '..PWWWWWP..', '..PWWWWWP..', '...PWWWP...']
const WATER = 13

/** The plant as it is: its leaves turn when it is thirsty, and the pot fills as you water it. */
function drawn(p: Plant): Block[][] {
  const { flower, rows } = DRAWN[p.id]
  let dry = WATER - Math.round(p.wet * WATER)
  const ink: Record<string, Block> = {
    L: thirsty(p) ? { state: 'review', hue: 'amber' } : { state: 'done', hue: p.id === 'monstera' ? 'teal' : 'green' },
    F: { state: thirsty(p) ? 'review' : 'done', hue: flower },
    T: { state: 'review' },
    P: { state: 'done' },
  }
  return [...rows, ...POT].map((row) =>
    [...row].map((c): Block => {
      if (c === 'W') return dry-- > 0 ? { state: 'review' } : { state: 'done', hue: 'blue' }
      return ink[c] ?? { state: 'todo' }
    }),
  )
}
const DAYS = ['Today', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun', 'Mon', 'Tue', 'Wed', 'Thu']

function Root() {
  const [plants, setPlants] = createSignal(PLANTS)
  const timers = new Set<ReturnType<typeof setInterval>>()
  onCleanup(() => {
    for (const t of timers) clearInterval(t)
  })
  const wants = createMemo(() => plants().filter(thirsty).length)

  const water = (id: string) => {
    const timer = setInterval(() => {
      const p = plants().find((x) => x.id === id)
      if (!p || p.wet >= p.likes[1] - 0.02) {
        clearInterval(timer)
        timers.delete(timer)
        return
      }
      setPlants(plants().map((x) => (x.id === id ? { ...x, wet: x.wet + 0.03 } : x)))
    }, 45)
    timers.add(timer)
  }

  /** A computer's window has room for the plants themselves. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const side = () =>
    Math.min(roomy() ? 12 : 13, Math.floor(((iii.env.width - (roomy() ? 92 : 56)) / (roomy() ? 6 : 3) - 34 - 30) / 11))

  const Small = () => (
    <Scroll weight={1}>
      <Column gap={16} padding={16}>
        <Tiles ids={plants().map((p) => p.id)} layouts={[{ rows: [{ each: plants().map((p) => p.id), min: 160 }] }]}>
          <For each={PLANTS}>
            {(first) => {
              const p = () => plants().find((x) => x.id === first.id) ?? first
              return (
                <Card gap={6} tone={thirsty(p()) ? 'attention' : 'default'}>
                  <Row gap={8}>
                    <Icon name="leaf" size={18} hue={first.hue} />
                    <Text role="strong" weight={1} maxLines={1}>
                      {first.name}
                    </Text>
                  </Row>
                  <Row justify="center" padding={[6, 0, 0, 0]}>
                    <Gauge
                      kind="half"
                      size={116}
                      value={p().wet}
                      hue={first.hue}
                      text={`${Math.round(p().wet * 100)}`}
                      label="wet"
                    />
                  </Row>
                  <Text role="smallStrong" tone={thirsty(p()) ? 'attention' : drowned(p()) ? 'danger' : 'default'}>
                    {says(p())}
                  </Text>
                  <Text role="small" tone="muted">
                    {first.where}
                  </Text>
                  <Button
                    small
                    kind={thirsty(p()) ? 'primary' : 'soft'}
                    enabled={!drowned(p())}
                    onPress={() => water(first.id)}
                  >
                    Water it
                  </Button>
                </Card>
              )
            }}
          </For>
        </Tiles>
        <Card gap={12}>
          <Text role="strong">The next ten days</Text>
          <For each={PLANTS}>
            {(first) => {
              const p = () => plants().find((x) => x.id === first.id) ?? first
              return (
                <Row gap={10}>
                  <Text role="small" width={84} maxLines={1}>
                    {first.name}
                  </Text>
                  <Blocks
                    weight={1}
                    label={`${first.name}: ${says(p())}`}
                    hue={first.hue}
                    items={Array.from({ length: 10 }, (_, day) => ({
                      state: day === daysLeft(p()) ? 'done' : 'todo',
                    }))}
                  />
                </Row>
              )
            }}
          </For>
        </Card>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Column height={tall() + (roomy() ? 0 : 300)} gap={18} padding={16}>
        <For each={roomy() ? [PLANTS] : [PLANTS.slice(0, 3), PLANTS.slice(3)]}>
          {(shelf) => (
            <Row gap={12} align="stretch">
              <For each={shelf}>
                {(first) => {
                  const p = () => plants().find((x) => x.id === first.id) ?? first
                  const picture = createMemo(() => drawn(p()))
                  return (
                    <Card weight={1} gap={10} tone={thirsty(p()) ? 'attention' : 'default'}>
                      <Column gap={3} align="center">
                        <Index each={picture()}>
                          {(row) => (
                            <Row>
                              <Blocks size="square" side={side()} label={`A row of the ${first.name}`} items={row()} />
                            </Row>
                          )}
                        </Index>
                      </Column>
                      <Column gap={0}>
                        <Text role="heading" maxLines={1}>
                          {first.name}
                        </Text>
                        <Text role="small" tone="muted">
                          {first.where}
                        </Text>
                      </Column>
                      <Row justify="spaceBetween">
                        <Text
                          role="smallStrong"
                          tone={thirsty(p()) ? 'attention' : drowned(p()) ? 'danger' : 'default'}
                        >
                          {says(p())}
                        </Text>
                        <Text role="small" tone="muted">{`${Math.round(p().wet * 100)}%`}</Text>
                      </Row>
                      <Button
                        small
                        kind={thirsty(p()) ? 'primary' : 'soft'}
                        enabled={!drowned(p())}
                        onPress={() => water(first.id)}
                      >
                        Water it
                      </Button>
                    </Card>
                  )
                }}
              </For>
            </Row>
          )}
        </For>
        <Column weight={1} gap={6} justify="spaceBetween">
          <Row gap={10}>
            <Text role="heading" width={110}>
              Ten days
            </Text>
            <For each={DAYS}>
              {(day, i) => (
                <Text role="small" weight={1} tone={i() === 0 ? 'default' : 'muted'}>
                  {day}
                </Text>
              )}
            </For>
          </Row>
          <For each={PLANTS}>
            {(first) => {
              const p = () => plants().find((x) => x.id === first.id) ?? first
              return (
                <Row gap={10}>
                  <Text width={110} maxLines={1}>
                    {first.name}
                  </Text>
                  <Blocks
                    weight={1}
                    height={24}
                    label={`${first.name}: ${says(p())}`}
                    hue="blue"
                    items={Array.from({ length: 10 }, (_, day) => ({
                      // Its next drink, and those after it at the pace it dries.
                      state:
                        !drowned(p()) &&
                        day >= daysLeft(p()) &&
                        (day - daysLeft(p())) % Math.max(1, Math.round((p().likes[1] - p().likes[0]) / p().dries)) === 0
                          ? 'done'
                          : 'todo',
                    }))}
                  />
                </Row>
              )
            }}
          </For>
        </Column>
      </Column>
    </Scroll>
  )

  return (
    <Page title="Plants" subtitle={wants() ? `${wants()} is thirsty` : 'Everybody is fine'}>
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
