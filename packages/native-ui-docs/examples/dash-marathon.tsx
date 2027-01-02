/**
 * Sixteen weeks to a marathon, a square a day: the fuller, the longer the
 * run. The finish time is where the line goes from here, with how sure that
 * is. Finishing today's run fills its square and moves the line. A larger
 * window adds the course, with how long each kilometre takes.
 */
import {
  Badge,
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
  HeatGrid,
  iii,
  Page,
  Row,
  Scroll,
  Show,
  Stat,
  Text,
} from '@iii-dev/native-ui'

const DAY = 86_400_000
const WEEKS = 16
const NAMES = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']
/** Kilometres of each day of a week, before it grows with the weeks. */
const PLAN = [0, 6, 8, 0, 6, 4, 14]
/** The day we are at: the eleventh week, its Wednesday. */
const WEEK = 10
const WEEKDAY = 2
/** Weeks with less, so that the legs grow. */
const EASY = [3, 7, 11, 14, 15]

const plan = (w: number, d: number) => Math.round(PLAN[d] * (EASY.includes(w) ? 0.6 : 1) * (0.75 + w * 0.085))
const LONGEST = Math.max(...Array.from({ length: WEEKS }, (_, w) => plan(w, 6)))
const isPast = (w: number, d: number) => w < WEEK || (w === WEEK && d < WEEKDAY)
/** Two days that didn't happen. */
const missed = (w: number, d: number) => (w === 4 && d === 1) || (w === 5 && d === 4)

/** Minutes for the whole of it, as each week's runs say. */
const FINISH = [262, 259, 257, 258, 252, 249, 247, 248, 243, 240]

const clock = (min: number) => `${Math.floor(min / 60)}:${String(Math.round(min % 60)).padStart(2, '0')}`

/** Metres over the sea at each kilometre of the course: up from the river, along it, and up again. */
const COURSE = Array.from({ length: 43 }, (_, km) =>
  Math.round(
    12 +
      46 * Math.exp(-(((km - 5) / 3.2) ** 2)) +
      30 * Math.exp(-(((km - 17) / 2.4) ** 2)) +
      68 * Math.exp(-(((km - 36) / 4) ** 2)),
  ),
)
/** Seconds a kilometre takes: more uphill, and more as the legs go. */
const paceAt = (km: number, minutes: number) => {
  const climbs = (COURSE[km] - COURSE[Math.max(0, km - 1)]) * 1.6
  return Math.round((minutes * 60) / 42.2 + climbs + (km - 21) * 0.5)
}

function Root() {
  const race = Date.now() + ((WEEKS - WEEK) * 7 - WEEKDAY - 1) * DAY
  const [ran, setRan] = createSignal(false)
  const [picked, setPicked] = createSignal<readonly [number, number]>([WEEKDAY, WEEK])
  const today = plan(WEEK, WEEKDAY)
  const finish = createMemo(() => (ran() ? 237 : 239))
  const total = createMemo(() => {
    let km = ran() ? today : 0
    for (let w = 0; w < WEEKS; w++) for (let d = 0; d < 7; d++) if (isPast(w, d) && !missed(w, d)) km += plan(w, d)
    return km
  })
  const runIt = () => {
    setRan(true)
    iii.ui.toast('Two minutes faster than last week')
  }
  /** Every day of the plan, as full as it was long. */
  const days = createMemo(() =>
    Array.from({ length: WEEKS }, (_, w) =>
      NAMES.map((name, d) => {
        const past = isPast(w, d) || (w === WEEK && d === WEEKDAY && ran())
        const km = plan(w, d)
        return {
          r: d,
          c: w,
          level: past && !missed(w, d) ? km / LONGEST : undefined,
          ahead: !past && km > 0,
          tone: missed(w, d) ? ('danger' as const) : undefined,
          label: `Week ${w + 1}, ${name}, ${km} km`,
        }
      }),
    ).flat(),
  )
  const words = () => {
    const [d, w] = picked()
    const km = plan(w, d)
    const what = km === 0 ? 'rest' : missed(w, d) ? 'missed' : `${km} km`
    return `Week ${w + 1}, ${NAMES[d]}: ${what}`
  }

  /** A computer's window has room for every day of the plan, and for the course. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const [km, setKm] = createSignal(36)
  const pace = () => clock(paceAt(km(), finish()))
  const Finish = () => (
    <>
      <Column gap={0}>
        <Text tone="muted">You finish in</Text>
        <Text role="display" size={96}>
          {clock(finish())}
        </Text>
        <Row gap={5}>
          <Countdown kind="text" until={race} role="strong" />
          <Text tone="muted">until the start</Text>
        </Row>
      </Column>
      <Card gap={12} tone={ran() ? 'success' : 'accent'}>
        <Text role="heading">{ran() ? 'Today is done' : `Today: ${today} km, easy`}</Text>
        <Text tone="muted">{ran() ? '5:31 a kilometre' : 'Slow enough to talk while you run.'}</Text>
        <Button kind="primary" icon="check" visible={!ran()} onPress={runIt}>
          I ran it
        </Button>
      </Card>
    </>
  )

  const Small = () => (
    <Scroll weight={1}>
      <Column gap={16} padding={16}>
        <Row justify="spaceBetween" align="end">
          <Column gap={0}>
            <Text tone="muted">You finish in</Text>
            <Text role="display" size={68}>
              {clock(finish())}
            </Text>
          </Column>
          <Column gap={2} align="end" padding={[0, 0, 12, 0]}>
            <Countdown kind="text" until={race} role="strong" />
            <Text role="small" tone="muted">
              until the start
            </Text>
          </Column>
        </Row>

        <Card gap={12} tone={ran() ? 'success' : 'accent'}>
          <Row justify="spaceBetween">
            <Text role="strong">{ran() ? 'Today is done' : `Today: ${today} km, easy`}</Text>
            <Badge variant={ran() ? 'ok' : 'accent'}>{ran() ? '5:31 a kilometre' : 'Talk while you run'}</Badge>
          </Row>
          <Button kind="primary" icon="check" visible={!ran()} onPress={runIt}>
            I ran it
          </Button>
        </Card>

        <Card gap={10}>
          <Row justify="spaceBetween">
            <Text role="strong">Sixteen weeks</Text>
            <Text role="small" tone="muted">
              {words()}
            </Text>
          </Row>
          <HeatGrid
            cell={14}
            hue="amber"
            rows={NAMES}
            columns={Array.from({ length: WEEKS }, (_, w) => (w % 4 === 0 ? String(w + 1) : ''))}
            selected={picked()}
            onSelect={(r, c) => setPicked([r, c])}
            cells={days()}
          />
        </Card>

        <Card gap={8}>
          <Text role="strong">Where the time goes</Text>
          <Chart
            height={170}
            min={222}
            max={266}
            series={[...FINISH, finish()]}
            hues={['amber']}
            ahead={[finish() - 2, finish() - 3, finish() - 5, finish() - 6, finish() - 6]}
            cone={{
              series: 0,
              low: [finish() - 4, finish() - 7, finish() - 11, finish() - 13, finish() - 14],
              high: [finish(), finish() + 1, finish() + 1, finish() + 2, finish() + 3],
            }}
            thresholds={[{ value: 240, tone: 'success', label: 'Four hours' }]}
            axes
            yLabels={false}
            ticks={[
              { x: 0, label: 'Week 1' },
              { x: WEEK, label: 'Now' },
              { x: WEEKS - 1, label: 'Race' },
            ]}
            a11yLabel="The finish time each week, and where it goes"
          />
        </Card>

        <Row gap={12} align="stretch">
          <Stat weight={1} label="So far" value={String(total())} unit="km" icon="activity" hue="amber" />
          <Stat
            weight={1}
            label="Heart, at rest"
            value="51"
            unit="bpm"
            icon="heart"
            hue="rose"
            delta="-6"
            deltaTone="success"
          />
        </Row>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall() + (roomy() ? 0 : 200)} gap={28} padding={16} align="stretch">
        <Column width={260} gap={14} visible={roomy()}>
          <Finish />
          <Column weight={1} />
          <Divider />
          <For
            each={[
              { name: 'So far', value: () => `${total()} km` },
              { name: 'Longest run', value: () => `${plan(9, 6)} km` },
              { name: 'Heart, at rest', value: () => '51 bpm' },
              { name: 'Shoes', value: () => '412 km old' },
            ]}
          >
            {(n) => (
              <Row justify="spaceBetween">
                <Text tone="muted">{n.name}</Text>
                <Text role="strong">{n.value()}</Text>
              </Row>
            )}
          </For>
        </Column>
        <Column weight={1} gap={18}>
          <Show when={!roomy()}>
            <Row gap={28} align="stretch">
              <Finish />
            </Row>
          </Show>
          <Row justify="spaceBetween">
            <Text role="heading">Sixteen weeks</Text>
            <Text tone="muted">{words()}</Text>
          </Row>
          <HeatGrid
            hue="amber"
            rows={NAMES}
            columns={Array.from({ length: WEEKS }, (_, w) => String(w + 1))}
            selected={picked()}
            onSelect={(r, c) => setPicked([r, c])}
            cells={days()}
          />
          <Row weight={1} gap={28} align="stretch">
            <Column weight={1} gap={8}>
              <Text role="strong">Where the time goes</Text>
              <Chart
                weight={1}
                min={222}
                max={266}
                series={[...FINISH, finish()]}
                hues={['amber']}
                ahead={[finish() - 2, finish() - 3, finish() - 5, finish() - 6, finish() - 6]}
                cone={{
                  series: 0,
                  low: [finish() - 4, finish() - 7, finish() - 11, finish() - 13, finish() - 14],
                  high: [finish(), finish() + 1, finish() + 1, finish() + 2, finish() + 3],
                }}
                thresholds={[{ value: 240, tone: 'success', label: 'Four hours' }]}
                axes
                yLabels={false}
                ticks={[
                  { x: 0, label: 'Week 1' },
                  { x: WEEK, label: 'Now' },
                  { x: WEEKS - 1, label: 'Race' },
                ]}
                a11yLabel="The finish time each week, and where it goes"
              />
            </Column>
            <Column weight={1} gap={8}>
              <Row justify="spaceBetween">
                <Text role="strong">The course</Text>
                <Text role="small" tone="muted">{`Kilometre ${km()} in ${pace()}, ${COURSE[km()]} m up`}</Text>
              </Row>
              <Chart
                kind="area"
                weight={1}
                min={0}
                series={COURSE}
                hues={['teal']}
                labels={COURSE.map((_, i) => String(i))}
                unit="m"
                axes
                selected={km()}
                onSelect={setKm}
                a11yLabel="How high the course is at each kilometre"
              />
            </Column>
          </Row>
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Marathon" subtitle="Lisbon, 42.2 km">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
