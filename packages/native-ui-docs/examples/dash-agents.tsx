/**
 * What the agents cost today: one number, the hours behind it by model, and
 * who is still at work. A press on a model keeps its hours and its agents; a
 * press on a day shows that day. The bill grows while you look at it. A
 * computer also opens one of them: what it did, and what is on its screen.
 */
import {
  Avatar,
  Badge,
  Blocks,
  Card,
  Chart,
  Chip,
  CodeView,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  iii,
  Meter,
  onCleanup,
  onMount,
  Page,
  Row,
  Scroll,
  Show,
  Spacer,
  Spine,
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

/** What each of them did so far, the last one still going on. */
const LOG: Record<string, string[]> = {
  Mira: [
    'Read the old export, 1,204 lines',
    'Found three ways to write a date',
    'Wrote the new one beside it',
    'Ran both on 40,000 invoices',
    'Two differ, and both are on a leap day',
    'Fixing the leap day',
  ],
  Otto: [
    'Opened the threads, the newest first',
    'Sorted them into nine subjects',
    'Read the 140 about invoices',
    'Writing down what they ask the most',
  ],
  Pip: [
    'Listed the 318 tests',
    'Moved them, a folder at a time',
    'Nine failed, all for the clock',
    'Gave them a clock of their own',
    'All 318 pass',
    'Opened the pull request',
  ],
  June: [
    'Looked at 900 photos',
    'Named 31 kinds of chair',
    'Asked whether a beanbag is one',
    'It is',
    'Tagging the last 200',
  ],
}
/** What is on the screen of each one. */
const SCREEN: Record<string, string> = {
  Mira: `export function dueDate(sent: Date, months: number) {
  const due = addMonths(sent, months)
  due.setDate(Math.min(dayOf(sent), lastDay(due)))
  return due
}`,
  Otto: `invoices      140 threads   "where is my invoice"
sign in        31 threads   "the code never arrives"
delivery       22 threads   "can I change the day"
everything     21 threads`,
  Pip: `const clock = vi.useFakeTimers({ now: 1_735_000_000_000 })

✓ 318 tests in 42 files
  9 of them on a clock of their own`,
  June: `photo-0812.jpg   chair, wing, green
photo-0813.jpg   chair, folding
photo-0814.jpg   beanbag (a chair)
photo-0815.jpg   stool, not a chair`,
}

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

  /** A computer's window has room for what one of them is doing. */
  const large = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const [picked, setPicked] = createSignal('Mira')
  const one = createMemo(() => agents().find((a) => a.name === picked()) ?? agents()[0])
  const costOf = (a: (typeof AGENTS)[number]) => a.cost + (a.live ? extra() / 3 : 0)

  const Small = () => (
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Column height={tall()} gap={22} padding={16}>
        <Column gap={10}>
          <Row gap={12} align="end">
            <Text role="display" size={76}>
              {money(shown())}
            </Text>
            <Text tone="muted" weight={1} padding={[0, 0, 14, 0]}>
              {`${today() ? 'today' : `on ${DAYS[day()]}`}, ${model() === null ? 'of a $60 budget' : `on ${MODELS[model() as number].name}`}`}
            </Text>
            <For each={MODELS}>
              {(m, i) => (
                <Chip selected={model() === i()} onPress={() => setModel((was) => (was === i() ? null : i()))}>
                  {m.name}
                </Chip>
              )}
            </For>
          </Row>
          <Meter
            values={MODELS.map((m) => Number((total() * m.share).toFixed(2)))}
            hues={MODELS.map((m) => m.hue)}
            labels={MODELS.map((m) => m.name)}
            max={60}
            thickness={26}
            legend
            selected={model()}
            onSelect={(i) => setModel((was) => (was === i ? null : i))}
          />
        </Column>
        <Row weight={1} gap={24} align="stretch">
          <Column width={290} gap={10}>
            <For each={agents()}>
              {(a) => (
                <Card weight={1} gap={10} selected={one()?.name === a.name} onPress={() => setPicked(a.name)}>
                  <Row gap={12}>
                    <Avatar name={a.name} hue={MODELS[a.model].hue} size={40} status={a.live ? 'ok' : undefined} />
                    <Column weight={1} gap={0}>
                      <Text role="strong">{a.name}</Text>
                      <Text role="small" tone="muted" maxLines={1}>
                        {a.on}
                      </Text>
                    </Column>
                    <Text role="strong">{money(costOf(a))}</Text>
                  </Row>
                  <Column weight={1} />
                  <Blocks
                    label={`${a.step} of ${a.steps} steps`}
                    hue={MODELS[a.model].hue}
                    height={12}
                    items={Array.from({ length: a.steps }, (_, i) => ({
                      state: i < a.step ? 'done' : i === a.step ? 'doing' : 'todo',
                    }))}
                  />
                </Card>
              )}
            </For>
          </Column>
          <Column weight={1} gap={18}>
            <Column gap={2}>
              <Text role="title">{one()?.on ?? ''}</Text>
              <Text tone="muted">
                {`${one()?.name}, on ${MODELS[one()?.model ?? 0].name}. ${one()?.live ? `Step ${(one()?.step ?? 0) + 1} of ${one()?.steps}` : 'Done'}`}
              </Text>
            </Column>
            <Spine
              labelWidth={52}
              gap={20}
              items={(LOG[one()?.name ?? 'Mira'] ?? []).map((_, i, all) => ({
                label: `15:${String(8 + i * 7).padStart(2, '0')}`,
                mark: one()?.live && i === all.length - 1 ? ('dot' as const) : ('done' as const),
                tone: 'muted' as const,
              }))}
            >
              <For each={LOG[one()?.name ?? 'Mira'] ?? []}>{(line) => <Text>{line}</Text>}</For>
            </Spine>
            <Column weight={1} />
            <CodeView
              text={SCREEN[one()?.name ?? 'Mira'] ?? ''}
              language={one()?.name === 'Mira' ? 'typescript' : 'log'}
            />
          </Column>
          <Column width={330} gap={18}>
            <Column weight={1} gap={8}>
              <Text role="strong">By the hour</Text>
              <Chart
                kind="area"
                weight={1}
                series={hours()}
                hues={MODELS.map((m) => m.hue)}
                labels={HOURS.map((_, i) => `${String(i + 8).padStart(2, '0')}:00`)}
                min={0}
                axes
                a11yLabel="Money by the hour, for each model"
              />
            </Column>
            <Column weight={1} gap={8}>
              <Row justify="spaceBetween">
                <Text role="strong">This week</Text>
                <Text role="strong">{money(SPENT.reduce((a, b) => a + b, extra()))}</Text>
              </Row>
              <Chart
                kind="bar"
                weight={1}
                series={SPENT.map((v, i) => (i === DAYS.length - 1 ? v + extra() : v))}
                hues={['purple']}
                labels={DAYS}
                axes
                yLabels={false}
                selected={day()}
                onSelect={setDay}
                a11yLabel="Money by day"
              />
            </Column>
          </Column>
        </Row>
      </Column>
    </Scroll>
  )

  return (
    <Page title="Agent bill" subtitle="4 agents, one budget">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
