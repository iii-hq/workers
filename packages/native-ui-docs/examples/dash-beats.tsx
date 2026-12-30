/**
 * A drum machine you can look at. Five sounds, sixteen steps each: a press
 * puts a hit there, the head goes round, and what is hit now lights its
 * level. There is no sound in it, so it can stay on your desk all day.
 */
import {
  Blocks,
  Button,
  Card,
  Chip,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  Gauge,
  type Hue,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Slider,
  Text,
  Tiles,
  Waveform,
} from '@iii-dev/native-ui'

const STEPS = 16
const SOUNDS: { id: string; name: string; hue: Hue }[] = [
  { id: 'kick', name: 'Kick', hue: 'rose' },
  { id: 'snare', name: 'Snare', hue: 'amber' },
  { id: 'hat', name: 'Hat', hue: 'teal' },
  { id: 'clap', name: 'Clap', hue: 'purple' },
  { id: 'cow', name: 'Cowbell', hue: 'blue' },
]
const BEATS: Record<string, string[]> = {
  House: ['x...x...x...x...', '....x.......x...', '..x...x...x...x.', '....x.......x..x', '................'],
  'Slow funk': ['x..x..x...x.....', '....x..x....x...', 'x.x.x.x.x.x.x.xx', '................', '..........x...x.'],
  Marching: ['x.......x.......', 'x.xxx.x.x.xxx.x.', '....x.......x...', '................', 'x...............'],
}
const read = (beat: string) => BEATS[beat].map((line) => [...line].map((c) => c === 'x'))

function Root() {
  const [grid, setGrid] = createSignal(read('House'))
  const [beat, setBeat] = createSignal<string | null>('House')
  const [step, setStep] = createSignal(0)
  const [playing, setPlaying] = createSignal(true)
  const [tempo, setTempo] = createSignal(112)
  let timer: ReturnType<typeof setTimeout> | undefined
  const tick = () => {
    if (playing()) setStep((s) => (s + 1) % STEPS)
    timer = setTimeout(tick, 60_000 / tempo() / 4)
  }
  onMount(tick)
  onCleanup(() => clearTimeout(timer))

  const flip = (sound: number, at: number) => {
    setBeat(null)
    setGrid(grid().map((line, i) => (i === sound ? line.map((on, s) => (s === at ? !on : on)) : line)))
  }
  /** How loud each step is: all that hits on it. */
  const loud = createMemo(() =>
    Array.from({ length: STEPS }, (_, s) =>
      grid().reduce((n, line, i) => n + (line[s] ? (i === 0 ? 0.42 : 0.22) : 0), 0.06),
    ),
  )
  const wave = createMemo(() => loud().flatMap((v) => [v, v * 0.62, v * 0.34, v * 0.16].map((x) => Math.min(1, x))))
  const hits = createMemo(() => grid().reduce((n, line) => n + line.filter(Boolean).length, 0))

  return (
    <Page title="Beat box" subtitle={beat() ?? 'Yours'}>
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['grid', 'wave', 'tempo', 'level']}
            layouts={[
              {
                rows: [
                  { each: ['grid', 'wave'], min: 300 },
                  { each: ['tempo', 'level'], min: 150 },
                ],
              },
              {
                from: 720,
                rows: [
                  { cells: [{ tiles: ['grid'] }] },
                  {
                    cells: [
                      { w: 3, tiles: ['wave'] },
                      { w: 2, tiles: ['tempo'] },
                      { width: 170, tiles: ['level'] },
                    ],
                  },
                ],
              },
            ]}
          >
            <Card gap={14}>
              <Row gap={8} wrap>
                <For each={Object.keys(BEATS)}>
                  {(name) => (
                    <Chip
                      selected={beat() === name}
                      onPress={() => {
                        setGrid(read(name))
                        setBeat(name)
                      }}
                    >
                      {name}
                    </Chip>
                  )}
                </For>
              </Row>
              <For each={SOUNDS}>
                {(sound, i) => (
                  <Row gap={10}>
                    <Text role="small" width={56} tone={grid()[i()][step()] && playing() ? 'default' : 'muted'}>
                      {sound.name}
                    </Text>
                    <Blocks
                      weight={1}
                      size="line"
                      height={38}
                      hue={sound.hue}
                      label={`${sound.name}, ${grid()[i()].filter(Boolean).length} hits`}
                      selected={playing() ? `${sound.id}-${step()}` : null}
                      onSelect={(id) => flip(i(), Number(id.slice(sound.id.length + 1)))}
                      items={grid()[i()].map((on, s) => ({
                        id: `${sound.id}-${s}`,
                        state: on ? 'done' : 'todo',
                        label: `${sound.name}, step ${s + 1}`,
                      }))}
                    />
                  </Row>
                )}
              </For>
            </Card>
            <Card gap={10}>
              <Text role="strong">What it would sound like</Text>
              <Waveform height={92} peaks={wave()} hue="rose" progress={(step() + 0.5) / STEPS} a11yLabel="The beat" />
            </Card>
            <Card gap={12}>
              <Row align="end" gap={6}>
                <Text role="display">{String(tempo())}</Text>
                <Text role="small" tone="muted" padding={[0, 0, 6, 0]}>
                  beats a minute
                </Text>
              </Row>
              <Slider value={tempo()} min={60} max={180} step={2} hue="purple" a11yLabel="Tempo" onChange={setTempo} />
              <Button
                small
                kind={playing() ? 'soft' : 'primary'}
                icon={playing() ? 'pause' : 'play'}
                onPress={() => setPlaying(!playing())}
              >
                {playing() ? 'Stop' : 'Play'}
              </Button>
            </Card>
            <Card gap={6}>
              <Text role="strong">Level</Text>
              <Row justify="center">
                <Gauge
                  kind="half"
                  size={128}
                  hue="green"
                  thresholds={[0.7, 0.9]}
                  value={playing() ? Math.min(1, loud()[step()]) : 0}
                  text={String(hits())}
                  label="hits"
                />
              </Row>
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
