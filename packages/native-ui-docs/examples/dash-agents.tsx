/**
 * What the agents cost today: one number, the hours behind it by model, and
 * who is still at work. A press on a model keeps its hours and its agents; a
 * press on a day shows that day. The bill grows while you look at it.
 */
import {
  Avatar,
  Badge,
  Blocks,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Spacer,
  StatusDot,
  Text,
  Tiles,
} from '@iii-dev/native-ui'

const MODELS: { name: string; hue: Hue; share: number }[] = [
  { name: 'Opus', hue: 'purple', share: 0.58 },
  { name: 'Sonnet', hue: 'blue', share: 0.31 },
  { name: 'Haiku', hue: 'teal', share: 0.11 },
]
const DAYS = ['Wed', 'Thu', 'Fri', 'Sat', 'Sun', 'Mon', 'Today']
const SPENT = [38.1, 52.4, 47.9, 6.2, 3.8, 44.6, 31.4]
/** How a day's money falls on its hours, 08 to 19. */
const HOURS = [2, 5, 9, 11, 8, 4, 7, 12, 14, 11, 6, 3]
const WHOLE = HOURS.reduce((a, b) => a + b, 0)

const AGENTS: { name: string; model: number; on: string; step: number; steps: number; cost: number; live?: boolean }[] =
  [
    { name: 'Mira', model: 0, on: 'Rewriting the invoice export', step: 6, steps: 9, cost: 9.12, live: true },
    { name: 'Otto', model: 0, on: 'Reading 214 support threads', step: 3, steps: 12, cost: 6.4, live: true },
    { name: 'Pip', model: 1, on: 'Moving the tests to Vitest', step: 8, steps: 8, cost: 4.87 },
    { name: 'June', model: 2, on: 'Tagging photos of chairs', step: 5, steps: 7, cost: 1.05, live: true },
  ]

const money = (n: number) => `$${n.toFixed(2)}`

function Root() {
  const [day, setDay] = createSignal(DAYS.length - 1)
  const [model, setModel] = createSignal<number | null>(null)
  const [extra, setExtra] = createSignal(0)
  onMount(() => {
    const timer = setInterval(() => setExtra((n) => n + 0.01 + Math.random() * 0.05), 1200)
    onCleanup(() => clearInterval(timer))
  })
  const today = () => day() === DAYS.length - 1
  const total = createMemo(() => SPENT[day()] + (today() ? extra() : 0))
  const shown = createMemo(() => total() * (model() === null ? 1 : MODELS[model() as number].share))
  const hours = createMemo(() =>
    MODELS.map((m, i) =>
      HOURS.map((h, at) => {
        if (today() && at > 8) return null
        if (model() !== null && model() !== i) return 0
        // Each model has its own rhythm: the small one works early, the big one late.
        const lean = 1 + (i - 1) * 0.06 * (6 - at)
        return Number(((total() * m.share * h * lean) / WHOLE).toFixed(2))
      }),
    ),
  )
  const agents = createMemo(() => AGENTS.filter((a) => model() === null || a.model === model()))

  return (
    <Page title="Agent bill" subtitle="4 agents, one budget">
      <Scroll weight={1}>
        <Column padding={16}>
          <Tiles
            ids={['total', 'hours', 'agents', 'week']}
            layouts={[
              { rows: [{ each: ['total', 'hours', 'agents', 'week'], min: 300 }] },
              {
                from: 720,
                rows: [
                  { cells: [{ width: 290, tiles: ['total'] }, { tiles: ['hours'] }] },
                  { cells: [{ tiles: ['agents'] }, { width: 290, tiles: ['week'] }] },
                ],
              },
            ]}
          >
            <Card gap={4}>
              <Text role="small" tone="muted">
                {today() ? 'Spent today' : `Spent on ${DAYS[day()]}`}
              </Text>
              <Text role="display" size={52}>
                {money(shown())}
              </Text>
              <Text role="small" tone="muted">
                {model() === null ? 'of a $60 budget' : `on ${MODELS[model() as number].name}`}
              </Text>
              <Spacer size={14} />
              <Meter
                values={MODELS.map((m) => Number((total() * m.share).toFixed(2)))}
                hues={MODELS.map((m) => m.hue)}
                labels={MODELS.map((m) => m.name)}
                max={60}
                thickness={14}
                legend
                selected={model()}
                onSelect={(i) => setModel((was) => (was === i ? null : i))}
              />
            </Card>
            <Card gap={8}>
              <Text role="strong">By the hour</Text>
              <Chart
                kind="area"
                height={196}
                series={hours()}
                hues={MODELS.map((m) => m.hue)}
                labels={HOURS.map((_, i) => `${String(i + 8).padStart(2, '0')}:00`)}
                legend={MODELS.map((m) => m.name)}
                min={0}
                axes
                a11yLabel="Money by the hour, for each model"
              />
            </Card>
            <Card gap={14}>
              <Text role="strong">{`${agents().filter((a) => a.live).length} still at work`}</Text>
              <For each={agents()}>
                {(a) => (
                  <Row gap={12}>
                    <Avatar name={a.name} hue={MODELS[a.model].hue} size={40} status={a.live ? 'ok' : undefined} />
                    <Column weight={1} gap={5}>
                      <Row gap={8}>
                        <Text role="smallStrong">{a.name}</Text>
                        <Text role="small" tone="muted" weight={1} maxLines={1}>
                          {a.on}
                        </Text>
                        <Text role="smallStrong">{money(a.cost + (a.live ? extra() / 3 : 0))}</Text>
                      </Row>
                      <Blocks
                        label={`${a.step} of ${a.steps} steps`}
                        hue={MODELS[a.model].hue}
                        items={Array.from({ length: a.steps }, (_, i) => ({
                          state: i < a.step ? 'done' : i === a.step ? 'doing' : 'todo',
                          live: a.live && i === a.step,
                        }))}
                      />
                    </Column>
                  </Row>
                )}
              </For>
            </Card>
            <Card gap={10}>
              <Row justify="spaceBetween">
                <Text role="strong">This week</Text>
                <Badge>{money(SPENT.reduce((a, b) => a + b, extra()))}</Badge>
              </Row>
              <Chart
                kind="bar"
                height={128}
                series={SPENT.map((v, i) => (i === DAYS.length - 1 ? v + extra() : v))}
                hues={['purple']}
                labels={DAYS}
                axes
                yLabels={false}
                selected={day()}
                onSelect={setDay}
                a11yLabel="Money by day"
              />
              <Row gap={6}>
                <StatusDot tone="ok" />
                <Text role="small" tone="muted">
                  Weekends stay quiet
                </Text>
              </Row>
            </Card>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
