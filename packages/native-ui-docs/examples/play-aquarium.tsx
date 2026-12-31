/**
 * The aquarium of the playground's written run: two needles in their safe
 * ranges, a heater to turn, and who has eaten.
 */
import {
  Avatar,
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  Gauge,
  type Hue,
  iii,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Slider,
  StatusPanel,
  Text,
  Tiles,
  Timestamp,
} from '@iii-dev/native-ui'

const HOUR = 3_600_000
const HUNGRY = 8 * HOUR
const start = Date.now()

const FISH: { name: string; kind: string; hue: Hue; fed: number }[] = [
  { name: 'Otis', kind: 'Betta', hue: 'blue', fed: start - 9.4 * HOUR },
  { name: 'Clementine', kind: 'Goldfish', hue: 'amber', fed: start - 2.1 * HOUR },
  { name: 'The twelve', kind: 'Neon tetras', hue: 'teal', fed: start - 5.3 * HOUR },
  { name: 'Gerald', kind: 'Snail, eats leftovers', hue: 'purple', fed: start - 8.6 * HOUR },
]
/** The water by the hour, since midnight. */
const NIGHT = [25.1, 24.9, 24.8, 24.6, 24.5, 24.5, 24.7, 25, 25.2, 25.4, 25.3, 25.2]

const share = (value: number, low: number, high: number) => (value - low) / (high - low)

function Root() {
  const [fish, setFish] = createSignal(FISH)
  const [water, setWater] = createSignal(25.2)
  const [heater, setHeater] = createSignal(25)
  const [acid, setAcid] = createSignal(7.1)
  onMount(() => {
    const timer = setInterval(() => {
      // Water follows its heater slowly, and never holds still.
      setWater(water() + (heater() - water()) * 0.12 + (Math.random() - 0.5) * 0.06)
      setAcid(Math.min(7.9, Math.max(6.3, acid() + (Math.random() - 0.5) * 0.04)))
    }, 900)
    onCleanup(() => clearInterval(timer))
  })
  const safe = () => water() >= 24 && water() <= 27
  const hungry = createMemo(() => fish().filter((f) => Date.now() - f.fed > HUNGRY))
  const feed = (names: string[]) => {
    setFish(fish().map((f) => (names.includes(f.name) ? { ...f, fed: Date.now() } : f)))
    iii.ui.toast(names.length > 1 ? 'Everybody ate' : `${names[0]} ate`)
  }

  return (
    <Page title="The aquarium" subtitle="120 litres by the window">
      <Scroll weight={1}>
        <Column padding={16} gap={12}>
          <StatusPanel
            visible={hungry().length > 0}
            variant="warn"
            headline={`${hungry()
              .map((f) => f.name)
              .join(' and ')} last ate over 8 hours ago`}
            detail="Fish forget. You shouldn’t."
          />
          <Tiles
            ids={['water', 'acid', 'heater', 'fish', 'day']}
            layouts={[
              {
                rows: [
                  { each: ['water', 'acid'], min: 150 },
                  { each: ['heater', 'fish', 'day'], min: 300 },
                ],
              },
              {
                from: 720,
                rows: [
                  { cells: [{ tiles: ['water'] }, { tiles: ['acid'] }, { w: 2, tiles: ['heater'] }] },
                  { cells: [{ tiles: ['fish'] }, { tiles: ['day'] }] },
                ],
              },
            ]}
          >
            <Card gap={6}>
              <Column align="center" gap={4}>
                <Gauge
                  kind="half"
                  size={132}
                  value={share(water(), 20, 30)}
                  text={`${water().toFixed(1)}°`}
                  label="24 to 27"
                  hue={safe() ? 'teal' : 'rose'}
                />
                <Text role="small" tone={safe() ? 'muted' : 'danger'}>
                  {safe() ? 'The water is fine' : water() > 27 ? 'Too warm for Otis' : 'Too cold for the tetras'}
                </Text>
              </Column>
            </Card>
            <Card gap={6}>
              <Column align="center" gap={4}>
                <Gauge
                  kind="half"
                  size={132}
                  value={share(acid(), 6, 8)}
                  text={acid().toFixed(1)}
                  label="6.5 to 7.5"
                  hue="purple"
                />
                <Text role="small" tone="muted">
                  pH, steady
                </Text>
              </Column>
            </Card>
            <Card gap={10}>
              <Text role="strong">The heater</Text>
              <Slider
                value={heater()}
                min={20}
                max={30}
                step={0.5}
                hue={heater() > 27 ? 'rose' : 'teal'}
                marks={[24, 27]}
                label={`${heater().toFixed(1)}°`}
                a11yLabel="Temperature of the heater"
                onChange={setHeater}
              />
              <Text role="small" tone="muted">
                Turn it and watch the needle go after it.
              </Text>
            </Card>
            <Card gap={14}>
              <Row justify="spaceBetween">
                <Text role="strong">Who ate</Text>
                <Button small kind="primary" onPress={() => feed(fish().map((f) => f.name))}>
                  Feed them all
                </Button>
              </Row>
              <For each={fish()}>
                {(f) => (
                  <Row gap={12}>
                    <Avatar name={f.name} icon="fish" hue={f.hue} size={38} />
                    <Column weight={1} gap={1}>
                      <Text role="strong">{f.name}</Text>
                      <Text role="small" tone="muted">
                        {f.kind}
                      </Text>
                    </Column>
                    <Timestamp
                      at={f.fed}
                      style="relative"
                      role="small"
                      tone={Date.now() - f.fed > HUNGRY ? 'warning' : 'muted'}
                    />
                    <Button small onPress={() => feed([f.name])}>
                      Feed
                    </Button>
                  </Row>
                )}
              </For>
            </Card>
            <Card gap={8}>
              <Text role="strong">Since midnight</Text>
              <Chart
                height={150}
                kind="area"
                series={[...NIGHT, water()]}
                hues={['teal']}
                min={23}
                max={28}
                thresholds={[
                  { value: 27, tone: 'warning', label: 'Too warm' },
                  { value: 24, tone: 'warning', label: 'Too cold' },
                ]}
                a11yLabel="Temperature of the water since midnight"
              />
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
