/**
 * The plants of a flat, the thirstiest first. Each says how wet its soil is
 * and when it wants water; one of them had too much. Watering fills the arc,
 * and the plant goes to the end of the line.
 */
import {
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
  onCleanup,
  Page,
  Row,
  Scroll,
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

  return (
    <Page title="Plants" subtitle={wants() ? `${wants()} is thirsty` : 'Everybody is fine'}>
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
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
