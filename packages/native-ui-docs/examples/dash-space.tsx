/**
 * A launch. The count runs by the host's clock, holds when asked and goes on
 * from where it was. Each desk says go before it is over; if one doesn't, the
 * count holds by itself. Then the line climbs, and in a larger window the
 * rocket does too.
 */
import {
  Badge,
  type Block,
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  Countdown,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  Gauge,
  Index,
  iii,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Stat,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'

const LONG = 45_000
const DESKS = ['Weather', 'Engines', 'Fuel', 'Radio', 'Range', 'Doctor']
/** Kilometres up, by the ten seconds. */
const CLIMB = [0, 1, 4, 9, 17, 28, 42, 60, 82, 108, 137, 169, 203, 238, 274, 308, 340, 368, 390, 404, 408]

/** The rocket, a letter a square: its Body, the Fuel in it and a window. */
const ROCKET = [
  '....B....',
  '...BBB...',
  '..BBBBB..',
  '..BBBBB..',
  '..BBWBB..',
  '..BBBBB..',
  '..FFFFF..',
  '..FFFFF..',
  '..FFFFF..',
  '..FFFFF..',
  '..FFFFF..',
  '..FFFFF..',
  '..FFFFF..',
  '..FFFFF..',
  '..BBBBB..',
  '.BBBBBBB.',
  'BB.BBB.BB',
  'B..BBB..B',
]
const TANK = 40
const SKY = [15, 29] as const
const STARS = [
  [2, 3],
  [12, 1],
  [7, 9],
  [13, 12],
  [1, 15],
  [4, 21],
  [11, 24],
  [8, 27],
]

function Root() {
  const [until, setUntil] = createSignal(Date.now() + LONG)
  /** What was left when the count was held, or null while it runs. */
  const [held, setHeld] = createSignal<number | null>(null)
  const [go, setGo] = createSignal(2)
  const [up, setUp] = createSignal(0)
  const [flying, setFlying] = createSignal(false)
  onMount(() => {
    const timer = setInterval(() => {
      if (flying()) setUp((n) => Math.min(CLIMB.length, n + 1))
    }, 500)
    onCleanup(() => clearInterval(timer))
  })
  const ready = () => go() === DESKS.length

  const hold = () => setHeld(Math.max(0, until() - Date.now()))
  const resume = () => {
    setUntil(Date.now() + (held() ?? LONG))
    setHeld(null)
  }
  const over = () => {
    if (ready()) return setFlying(true)
    setHeld(10_000)
  }
  const again = () => {
    setFlying(false)
    setUp(0)
    setGo(0)
    setHeld(null)
    setUntil(Date.now() + LONG)
  }
  const height = createMemo(() => CLIMB[Math.max(0, up() - 1)])

  /** A computer's window has room for the rocket. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const side = () => (roomy() ? Math.min(18, Math.floor((tall() - 32 - 28 * 4) / 29)) : 11)
  const [beat, setBeat] = createSignal(0)
  onMount(() => {
    const timer = setInterval(() => setBeat((n) => n + 1), 180)
    onCleanup(() => clearInterval(timer))
  })
  const fuel = () => Math.max(0.04, 1 - up() / CLIMB.length)
  const sky = createMemo(() => {
    const flies = flying()
    const now = flies ? beat() : 0
    const rows = Array.from({ length: SKY[1] }, () => Array.from({ length: SKY[0] }, (): Block => ({ state: 'todo' })))
    const put = (x: number, y: number, block: Block) => {
      if (rows[y]?.[x]) rows[y][x] = block
    }
    // The stars go by once it flies; the tower and the ground stay where they were.
    for (const [x, y] of STARS) put(x, (y + now) % SKY[1], { state: 'review', hue: flies ? 'blue' : 'none' })
    const gone = flies ? up() * 4 : 0
    for (let y = 7; y < 27; y++) {
      put(1, y + gone, { state: 'past' })
      if (y % 3 === 0) put(2, y + gone, { state: 'past' })
    }
    for (let x = 0; x < SKY[0]; x++) for (const y of [27, 28]) put(x, y + gone, { state: 'review', hue: 'green' })
    const top = flies ? 5 : 9
    let empty = TANK - Math.round(fuel() * TANK)
    ROCKET.forEach((row, y) => {
      ;[...row].forEach((c, x) => {
        if (c === 'B') put(x + 3, y + top, { state: 'done' })
        if (c === 'W') put(x + 3, y + top, { state: 'done', hue: 'blue' })
        if (c === 'F') put(x + 3, y + top, empty-- > 0 ? { state: 'review' } : { state: 'done', hue: 'amber' })
      })
    })
    if (flies)
      for (let y = 0; y < 5; y++)
        for (let x = 6 + Math.floor(y / 2); x <= 8 - Math.floor(y / 2); x++)
          if ((x + y + now) % 4) put(x, y + top + ROCKET.length, { state: 'done', hue: y < 2 ? 'amber' : 'rose' })
    return rows
  })

  const Small = () => (
    <Scroll weight={1}>
      <Column gap={16} padding={16}>
        <Card gap={14} tone={flying() ? 'success' : held() === null ? 'default' : 'attention'}>
          <Column align="center" gap={6} padding={[14, 0, 6, 0]}>
            <Badge variant={flying() ? 'ok' : held() === null ? 'accent' : 'warn'}>
              {flying()
                ? 'It flies'
                : held() === null
                  ? 'Until lift-off'
                  : ready()
                    ? 'On hold'
                    : 'On hold, a desk is missing'}
            </Badge>
            {flying() ? (
              <Text role="display" size={72}>{`${height()} km`}</Text>
            ) : held() === null ? (
              <Countdown kind="digits" until={until()} size={72} onEnd={over} />
            ) : (
              <Text role="display" size={72} tone="muted">
                {`0:${String(Math.ceil((held() ?? 0) / 1000)).padStart(2, '0')}`}
              </Text>
            )}
          </Column>
          <Row gap={8} justify="center">
            <Button visible={!flying() && held() === null} kind="destructive" icon="hand" onPress={hold}>
              Hold
            </Button>
            <Button
              visible={!flying() && held() !== null}
              kind="primary"
              icon="play"
              enabled={ready()}
              onPress={resume}
            >
              Go on
            </Button>
            <Button visible={flying()} kind="soft" icon="rotate-ccw" onPress={again}>
              Another one
            </Button>
          </Row>
        </Card>

        <Card gap={12}>
          <Row justify="spaceBetween">
            <Text role="strong">{ready() ? 'Everybody says go' : `${DESKS[go()]}, are you go?`}</Text>
            <Button small kind="primary" visible={!ready()} onPress={() => setGo((n) => n + 1)}>
              Go
            </Button>
          </Row>
          <Blocks
            size="tile"
            height={48}
            hue="blue"
            label={`${go()} of ${DESKS.length} desks say go`}
            items={DESKS.map((desk, i) => ({
              state: i < go() ? 'done' : i === go() ? 'doing' : 'todo',
              label: desk,
              w: 1,
            }))}
          />
          <Text role="small" tone="muted">
            {DESKS.join(', ')}
          </Text>
        </Card>

        <Card gap={8}>
          <Text role="strong">The way up</Text>
          <Chart
            kind="area"
            height={180}
            min={0}
            max={420}
            series={[CLIMB.map((km, i) => (i < Math.max(1, up()) ? km : null)), CLIMB]}
            hues={['blue', 'none']}
            tones={[null, 'faint']}
            labels={CLIMB.map((_, i) => `${Math.floor((i * 25) / 60)}:${String((i * 25) % 60).padStart(2, '0')}`)}
            legend={['Heron 7', 'The plan']}
            thresholds={[{ value: 100, label: 'Space' }]}
            unit="km"
            axes
            a11yLabel="How high it is, over the plan"
          />
        </Card>

        <Row gap={12} align="stretch">
          <Card weight={1} gap={8}>
            <Text role="strong">Fuel</Text>
            <Row justify="center">
              <Gauge kind="half" value={Math.max(0.04, 1 - up() / CLIMB.length)} hue="amber" size={124} />
            </Row>
          </Card>
          <Stat
            weight={1}
            label="Speed"
            value={flying() ? String(Math.round(up() * 0.38 * 10) / 10) : '0'}
            unit="km/s"
            icon="gauge"
            hue="teal"
            detail={flying() ? 'and faster' : 'standing still'}
            series={CLIMB.map((_, i) => (i < up() ? i * 0.38 : 0))}
            seriesKind="area"
          />
        </Row>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall()} gap={24} padding={16} align="stretch">
        <Column gap={side() >= 16 ? 4 : 3} justify="center">
          <Index each={sky()}>
            {(row) => (
              <Row>
                <Blocks size="square" side={side()} label="A row of the sky" items={row()} />
              </Row>
            )}
          </Index>
        </Column>
        <Column weight={1} gap={14}>
          <Row justify="spaceBetween">
            <Badge variant={flying() ? 'ok' : held() === null ? 'accent' : 'warn'}>
              {flying()
                ? 'It flies'
                : held() === null
                  ? 'Until lift-off'
                  : ready()
                    ? 'On hold'
                    : 'On hold, a desk is missing'}
            </Badge>
            <Row gap={8}>
              <Button visible={!flying() && held() === null} kind="destructive" icon="hand" onPress={hold}>
                Hold
              </Button>
              <Button
                visible={!flying() && held() !== null}
                kind="primary"
                icon="play"
                enabled={ready()}
                onPress={resume}
              >
                Go on
              </Button>
              <Button visible={flying()} kind="soft" icon="rotate-ccw" onPress={again}>
                Another one
              </Button>
            </Row>
          </Row>
          {flying() ? (
            <Text role="display" size={roomy() ? 132 : 84}>{`${height()} km`}</Text>
          ) : held() === null ? (
            <Countdown kind="digits" until={until()} size={roomy() ? 132 : 84} onEnd={over} />
          ) : (
            <Text role="display" size={roomy() ? 132 : 84} tone="muted">
              {`0:${String(Math.ceil((held() ?? 0) / 1000)).padStart(2, '0')}`}
            </Text>
          )}
          <Chart
            kind="area"
            weight={1}
            min={0}
            max={420}
            series={[CLIMB.map((km, i) => (i < Math.max(1, up()) ? km : null)), CLIMB]}
            hues={['blue', 'none']}
            tones={[null, 'faint']}
            labels={CLIMB.map((_, i) => `${Math.floor((i * 25) / 60)}:${String((i * 25) % 60).padStart(2, '0')}`)}
            legend={['Heron 7', 'The plan']}
            thresholds={[{ value: 100, label: 'Space' }]}
            unit="km"
            axes
            a11yLabel="How high it is, over the plan"
          />
        </Column>
        <Column width={roomy() ? 260 : 210} gap={0}>
          <Text role="heading" padding={[4, 0, 8, 0]}>
            {ready() ? 'Everybody says go' : `${DESKS[go()]}, are you go?`}
          </Text>
          <For each={DESKS}>
            {(desk, i) => (
              <Column gap={0}>
                <Divider />
                <Row gap={10} height={50}>
                  <StatusDot tone={i() < go() ? 'ok' : i() === go() ? 'warn' : 'ink'} />
                  <Text weight={1} tone={i() > go() ? 'muted' : 'default'}>
                    {desk}
                  </Text>
                  <Button small kind="primary" visible={i() === go()} onPress={() => setGo((n) => n + 1)}>
                    Go
                  </Button>
                  <Text role="smallStrong" tone="success" visible={i() < go()}>
                    Go
                  </Text>
                </Row>
              </Column>
            )}
          </For>
          <Divider />
          <Column weight={1} gap={12} justify="end">
            <Stat
              label="Speed"
              value={flying() ? String(Math.round(up() * 0.38 * 10) / 10) : '0'}
              unit="km/s"
              icon="gauge"
              hue="teal"
              detail={flying() ? 'and faster' : 'standing still'}
              series={CLIMB.map((_, i) => (i < up() ? i * 0.38 : 0))}
              seriesKind="area"
            />
            <Stat label="Fuel" value={String(Math.round(fuel() * 100))} unit="%" icon="flame" hue="amber" />
          </Column>
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Launch pad" subtitle="Heron 7, with 42 small satellites">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
