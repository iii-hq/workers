/**
 * A match while it is played, a minute each second. Who presses is a bar up
 * or down from the middle, three minutes each; what happened goes down the
 * side, newest first. After the whistle it can be played again. A larger
 * window has the pitch, with everybody on it.
 */
import {
  Avatar,
  Badge,
  type Block,
  Blocks,
  Button,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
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
  Spine,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

const TEAMS: { name: string; short: string; hue: Hue }[] = [
  { name: 'Harbour', short: 'HA', hue: 'blue' },
  { name: 'Northside', short: 'NO', hue: 'rose' },
]

interface Play {
  min: number
  team: 0 | 1
  kind: 'goal' | 'card' | 'save' | 'post'
  who: string
}
const PLAYS: Play[] = [
  { min: 8, team: 1, kind: 'save', who: 'Duarte, with one hand' },
  { min: 17, team: 0, kind: 'goal', who: 'Okafor, from far away' },
  { min: 29, team: 1, kind: 'card', who: 'Lindqvist, late' },
  { min: 41, team: 1, kind: 'goal', who: 'Sato, with the head' },
  { min: 58, team: 0, kind: 'post', who: 'Moreau hits the post' },
  { min: 63, team: 0, kind: 'card', who: 'Reyes, for asking' },
  { min: 72, team: 0, kind: 'goal', who: 'Moreau, this time in' },
  { min: 86, team: 1, kind: 'save', who: 'Duarte again' },
]
const LOOK: Record<Play['kind'], { icon: IconName; word: string }> = {
  goal: { icon: 'flag', word: 'Goal' },
  card: { icon: 'square', word: 'Card' },
  save: { icon: 'hand', word: 'Saved' },
  post: { icon: 'zap', word: 'So close' },
}
const START = 38
/** Minutes in a bar of the pressure. */
const SPAN = 3

/** Who presses in a minute: over 0 the first team, under it the second. */
function press(min: number): number {
  const wave = Math.sin(min / 5.3) * 5 + Math.sin(min / 2.1 + 1) * 3
  const goal = PLAYS.find((p) => p.kind === 'goal' && min <= p.min && min > p.min - 4)
  return Math.round(wave + (goal ? (goal.team === 0 ? 6 : -6) : 0))
}

/** The pitch in squares, and where each player of a team stands when nobody presses, along it and across it. */
const PITCH = [31, 17] as const
const STAND = [
  [0.02, 0.5],
  [0.17, 0.14],
  [0.14, 0.38],
  [0.14, 0.62],
  [0.17, 0.86],
  [0.36, 0.1],
  [0.32, 0.36],
  [0.32, 0.66],
  [0.36, 0.9],
  [0.56, 0.32],
  [0.54, 0.68],
]
function lineAt(x: number, y: number): boolean {
  const [w, h] = [PITCH[0] - 1, PITCH[1] - 1]
  const box = (from: number) => Math.abs(x - from) <= 4 && y >= 4 && y <= h - 4
  const edge = (from: number) => box(from) && (Math.abs(x - from) === 4 || y === 4 || y === h - 4)
  const round = Math.hypot(x - w / 2, y - h / 2)
  return x === 0 || x === w || y === 0 || y === h || x === w / 2 || edge(0) || edge(w) || (round > 2.6 && round < 3.5)
}
/** The largest square, up to 19, that fits so many of them in a room: 3 between small ones, 4 from 16 on. */
const sideFor = (room: number, many: number) => {
  const side = Math.min(19, Math.floor((room - (many - 1) * 4) / many))
  return side >= 16 ? side : Math.max(6, Math.min(15, Math.floor((room - (many - 1) * 3) / many)))
}

function Root() {
  const [min, setMin] = createSignal(START)
  onMount(() => {
    const timer = setInterval(() => {
      if (min() >= 90) return
      const next = min() + 1
      setMin(next)
      const goal = PLAYS.find((p) => p.min === next && p.kind === 'goal')
      if (goal) iii.ui.toast(`Goal! ${goal.who}`)
    }, 1000)
    onCleanup(() => clearInterval(timer))
  })
  const over = () => min() >= 90
  const plays = createMemo(() => PLAYS.filter((p) => p.min <= min()).reverse())
  const goals = (team: number) => plays().filter((p) => p.kind === 'goal' && p.team === team).length
  const pressure = createMemo(() =>
    Array.from({ length: 90 / SPAN }, (_, bar) => {
      const minutes = Array.from({ length: SPAN }, (_, i) => bar * SPAN + i).filter((m) => m <= min())
      return minutes.length ? minutes.reduce((sum, m) => sum + press(m), 0) : null
    }),
  )
  const count = (team: number, per: number) => Math.floor((min() + team * 7) / per)
  const ball = () => 54 + Math.round(4 * Math.sin(min() / 9))

  /** A computer's window has room for the pitch. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const side = () =>
    Math.min(sideFor(iii.env.width - (roomy() ? 556 : 36), PITCH[0]), sideFor(tall() - (roomy() ? 290 : 240), PITCH[1]))
  const pitch = createMemo(() => {
    const m = min()
    const [w, h] = [PITCH[0] - 1, PITCH[1] - 1]
    const rows = Array.from({ length: PITCH[1] }, (_, y) =>
      Array.from(
        { length: PITCH[0] },
        (_, x): Block => (lineAt(x, y) ? { state: 'todo' } : { state: 'review', hue: 'green' }),
      ),
    )
    const to = Math.max(-1, Math.min(1, press(m) / 12))
    const put = (x: number, y: number, block: Block) => {
      rows[Math.max(0, Math.min(h, Math.round(y)))][Math.max(0, Math.min(w, Math.round(x)))] = block
    }
    // Both teams move with who presses, and each player around their place.
    TEAMS.forEach((team, t) => {
      STAND.forEach(([along, across], i) => {
        const x = (t === 0 ? along : 1 - along) + (i > 0 ? to * 0.16 : 0)
        put(x * w + 1.4 * Math.sin(m * 0.9 + i * 2 + t), across * h + 1.2 * Math.cos(m * 0.7 + i * 3 + t), {
          state: 'done',
          hue: team.hue,
          label: team.name,
        })
      })
    })
    const goal = PLAYS.find((p) => p.min === m && p.kind === 'goal')
    if (goal) put(goal.team === 0 ? w : 0, h / 2, { state: 'done', live: true, label: 'The ball' })
    else put(w / 2 + to * w * 0.42, h / 2 + 6 * Math.sin(m * 1.3), { state: 'done', live: true, label: 'The ball' })
    return rows
  })
  const numbers = [
    { name: 'The ball', of: () => [ball(), 100 - ball()], unit: '%' },
    { name: 'Shots', of: () => [count(0, 7), count(1, 9)], unit: '' },
    { name: 'Corners', of: () => [count(0, 14), count(1, 20)], unit: '' },
    { name: 'Fouls', of: () => [count(0, 11), count(1, 8)], unit: '' },
    { name: 'Passes', of: () => [min() * 5 + 12, min() * 4 + 21], unit: '' },
  ]
  const Numbers = () => (
    <Column width={roomy() ? 230 : 320} gap={16}>
      <Row gap={8}>
        <Badge variant={over() ? 'default' : 'alert'}>{over() ? 'Full time' : `${min()}′`}</Badge>
        <Button small kind="soft" visible={over()} icon="rotate-ccw" onPress={() => setMin(0)}>
          Play it again
        </Button>
      </Row>
      <For each={numbers}>
        {(n) => (
          <Column gap={5}>
            <Row justify="spaceBetween">
              <Text role="smallStrong">{`${n.of()[0]}${n.unit}`}</Text>
              <Text role="small" tone="muted">
                {n.name}
              </Text>
              <Text role="smallStrong">{`${n.of()[1]}${n.unit}`}</Text>
            </Row>
            <Meter values={n.of()} hues={TEAMS.map((t) => t.hue)} labels={TEAMS.map((t) => t.name)} />
          </Column>
        )}
      </For>
    </Column>
  )
  const Events = () => (
    <Scroll weight={roomy() ? undefined : 1} width={roomy() ? 250 : undefined}>
      <Spine
        labelWidth={34}
        gap={12}
        items={plays().map((p) => ({
          label: `${p.min}′`,
          mark: 'dot' as const,
          tone: p.kind === 'goal' ? ('default' as const) : ('muted' as const),
        }))}
      >
        <For each={plays()}>
          {(p) => (
            <Row gap={10}>
              <Icon name={LOOK[p.kind].icon} size={18} hue={p.kind === 'card' ? 'amber' : TEAMS[p.team].hue} />
              <Column weight={1} gap={0}>
                <Text role={p.kind === 'goal' ? 'strong' : 'small'}>{LOOK[p.kind].word}</Text>
                <Text role="small" tone="muted" maxLines={1}>
                  {p.who}
                </Text>
              </Column>
            </Row>
          )}
        </For>
      </Spine>
    </Scroll>
  )

  const Small = () => (
    <Scroll weight={1}>
      <Column padding={16}>
        <Tiles
          ids={['score', 'press', 'numbers', 'plays']}
          layouts={[{ rows: [{ each: ['score', 'press', 'plays', 'numbers'], min: 300 }] }]}
        >
          <Card gap={12}>
            <Row justify="spaceBetween" padding={[8, 4]}>
              <Column align="center" gap={6} width={86}>
                <Avatar name={TEAMS[0].name} hue={TEAMS[0].hue} size={56} />
                <Text role="strong">{TEAMS[0].name}</Text>
              </Column>
              <Column align="center" gap={4}>
                <Text role="display" size={72}>{`${goals(0)}:${goals(1)}`}</Text>
                <Badge variant={over() ? 'default' : 'alert'}>{over() ? 'Full time' : `${min()}′`}</Badge>
              </Column>
              <Column align="center" gap={6} width={86}>
                <Avatar name={TEAMS[1].name} hue={TEAMS[1].hue} size={56} />
                <Text role="strong">{TEAMS[1].name}</Text>
              </Column>
            </Row>
            <Button small kind="soft" visible={over()} icon="rotate-ccw" onPress={() => setMin(0)}>
              Play it again
            </Button>
          </Card>
          <Card gap={8}>
            <Text role="strong">Who presses</Text>
            <Chart
              kind="bar"
              stack="opposed"
              height={190}
              series={[
                pressure().map((p) => (p === null ? null : Math.max(0, p))),
                pressure().map((p) => (p === null ? null : Math.max(0, -p))),
              ]}
              hues={TEAMS.map((t) => t.hue)}
              legend={TEAMS.map((t) => t.name)}
              axes
              yLabels={false}
              ticks={[
                { x: 0, label: '1′' },
                { x: 15, label: '45′' },
                { x: 29, label: '90′' },
              ]}
              a11yLabel="Who presses, three minutes a bar"
            />
          </Card>
          <Card gap={14}>
            <For
              each={[
                { name: 'The ball', of: () => [ball(), 100 - ball()], unit: '%' },
                { name: 'Shots', of: () => [count(0, 7), count(1, 9)], unit: '' },
                { name: 'Corners', of: () => [count(0, 14), count(1, 20)], unit: '' },
              ]}
            >
              {(n) => (
                <Column gap={5}>
                  <Row justify="spaceBetween">
                    <Text role="smallStrong">{`${n.of()[0]}${n.unit}`}</Text>
                    <Text role="small" tone="muted">
                      {n.name}
                    </Text>
                    <Text role="smallStrong">{`${n.of()[1]}${n.unit}`}</Text>
                  </Row>
                  <Meter values={n.of()} hues={TEAMS.map((t) => t.hue)} labels={TEAMS.map((t) => t.name)} />
                </Column>
              )}
            </For>
          </Card>
          <Card gap={12}>
            <Text role="strong">What happened</Text>
            <Spine
              labelWidth={34}
              gap={12}
              items={plays().map((p) => ({
                label: `${p.min}′`,
                mark: 'dot' as const,
                tone: p.kind === 'goal' ? ('default' as const) : ('muted' as const),
              }))}
            >
              <For each={plays()}>
                {(p) => (
                  <Row gap={10}>
                    <Icon name={LOOK[p.kind].icon} size={18} hue={p.kind === 'card' ? 'amber' : TEAMS[p.team].hue} />
                    <Column weight={1} gap={0}>
                      <Text role={p.kind === 'goal' ? 'strong' : 'small'}>{LOOK[p.kind].word}</Text>
                      <Text role="small" tone="muted" maxLines={1}>
                        {p.who}
                      </Text>
                    </Column>
                  </Row>
                )}
              </For>
            </Spine>
          </Card>
        </Tiles>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Column height={tall() + (roomy() ? 0 : 290)} gap={14} padding={16}>
        <Row gap={20} justify="center">
          <Text role="title" weight={1} align="end">
            {TEAMS[0].name}
          </Text>
          <Avatar name={TEAMS[0].name} hue={TEAMS[0].hue} size={48} />
          <Text role="display" size={76} width={150} align="center">{`${goals(0)}:${goals(1)}`}</Text>
          <Avatar name={TEAMS[1].name} hue={TEAMS[1].hue} size={48} />
          <Text role="title" weight={1}>
            {TEAMS[1].name}
          </Text>
        </Row>
        <Row gap={20} align="stretch">
          <Show when={roomy()}>
            <Numbers />
          </Show>
          <Column weight={1} gap={side() >= 16 ? 4 : 3} align="center">
            <Index each={pitch()}>
              {(row) => (
                <Row>
                  <Blocks size="square" side={side()} label="A row of the pitch" items={row()} />
                </Row>
              )}
            </Index>
          </Column>
          <Show when={roomy()}>
            <Events />
          </Show>
        </Row>
        <Show when={!roomy()}>
          <Row gap={28} align="stretch">
            <Numbers />
            <Events />
          </Row>
        </Show>
        <Chart
          weight={1}
          kind="bar"
          stack="opposed"
          series={[
            pressure().map((p) => (p === null ? null : Math.max(0, p))),
            pressure().map((p) => (p === null ? null : Math.max(0, -p))),
          ]}
          hues={TEAMS.map((t) => t.hue)}
          axes
          yLabels={false}
          ticks={[
            { x: 0, label: '1′' },
            { x: 15, label: '45′' },
            { x: 29, label: '90′' },
          ]}
          a11yLabel="Who presses, three minutes a bar"
        />
      </Column>
    </Scroll>
  )

  return (
    <Page title="Match day" subtitle={over() ? 'Full time' : min() < 45 ? 'First half' : 'Second half'}>
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
