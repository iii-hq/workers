/**
 * A launch. The count runs by the host's clock, holds when asked and goes on
 * from where it was. Each desk says go before it is over; if one doesn't, the
 * count holds by itself. Then the line climbs.
 */
import {
  Badge,
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  Countdown,
  createMemo,
  createSignal,
  defineApp,
  Gauge,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Stat,
  Text,
} from '@iii-dev/native-ui'

const LONG = 45_000
const DESKS = ['Weather', 'Engines', 'Fuel', 'Radio', 'Range', 'Doctor']
/** Kilometres up, by the ten seconds. */
const CLIMB = [0, 1, 4, 9, 17, 28, 42, 60, 82, 108, 137, 169, 203, 238, 274, 308, 340, 368, 390, 404, 408]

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

  return (
    <Page title="Launch pad" subtitle="Heron 7, with 42 small satellites">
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
              value={flying() ? String(Math.round(up() * 1.35 * 10) / 10) : '0'}
              unit="km/s"
              icon="gauge"
              hue="teal"
              detail={flying() ? 'and faster' : 'standing still'}
              series={CLIMB.map((_, i) => (i < up() ? i * 1.35 : 0))}
              seriesKind="area"
            />
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
