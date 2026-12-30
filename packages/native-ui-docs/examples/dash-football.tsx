/**
 * A match while it is played, a minute each second. Who presses is a bar up
 * or down from the middle, three minutes each; what happened goes down the
 * side, newest first. After the whistle it can be played again.
 */
import {
  Avatar,
  Badge,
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
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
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

  return (
    <Page title="Match day" subtitle={over() ? 'Full time' : min() < 45 ? 'First half' : 'Second half'}>
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['score', 'press', 'numbers', 'plays']}
            layouts={[
              { rows: [{ each: ['score', 'press', 'plays', 'numbers'], min: 300 }] },
              {
                from: 720,
                rows: [
                  {
                    cells: [
                      { w: 5, tiles: ['score', 'press'] },
                      { w: 3, tiles: ['plays', 'numbers'] },
                    ],
                  },
                ],
              },
            ]}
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
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
