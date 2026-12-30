/**
 * Will it leave on Friday? The answer is a sentence with a number to step:
 * one more agent moves the day it lands, on the line, on the road and in the
 * words. Under it, what each piece still needs. A larger window has every
 * piece on its days, and they move too.
 */
import {
  Blocks,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  For,
  type Hue,
  iii,
  Page,
  Road,
  Row,
  Scroll,
  Sentence,
  Show,
  Text,
  Timeline,
} from '@iii-dev/native-ui'

const DAY = 86_400_000
const DONE = [0, 3, 5, 9, 12, 14, 19, 22, 26]
const ALL = 40
/** Tickets a day, with 1 agent, with 2… The sixth mostly waits for the others. */
const PACE = [0.9, 1.7, 2.5, 3.2, 3.7, 3.9]
const AHEAD = 16
const DUE = DONE.length - 1 + 4

const CARS: { name: string; hue: Hue; done: number; doing: number; all: number; needs: string }[] = [
  { name: 'New checkout', hue: 'blue', done: 9, doing: 2, all: 13, needs: 'Two screens to review' },
  { name: 'Faster search', hue: 'purple', done: 8, doing: 1, all: 14, needs: 'The index builds until Thursday' },
  { name: 'Dark mode', hue: 'teal', done: 9, doing: 1, all: 13, needs: 'Emails are still white' },
]

const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/** The pieces of each one: the line it stands on, the day it started, counted from today, and how much there is. */
const PIECES: { car: number; line: number; id: string; name: string; from?: number; done: number; all: number }[] = [
  { car: 0, line: 0, id: 'cart', name: 'The cart, on one page', from: -8, done: 5, all: 5 },
  { car: 0, line: 1, id: 'bank', name: 'Cards and banks', from: -3, done: 4, all: 6 },
  { car: 0, line: 0, id: 'receipt', name: 'Receipts', done: 0, all: 2 },
  { car: 1, line: 0, id: 'index', name: 'The index', from: -6, done: 5, all: 7 },
  { car: 1, line: 1, id: 'filter', name: 'Filters', from: -4, done: 3, all: 5 },
  { car: 1, line: 1, id: 'guess', name: 'Guesses', done: 0, all: 2 },
  { car: 2, line: 0, id: 'screen', name: 'The screens', from: -8, done: 8, all: 9 },
  { car: 2, line: 1, id: 'mail', name: 'The emails', from: -1, done: 1, all: 4 },
]

function Root() {
  const [agents, setAgents] = createSignal(3)
  const pace = () => PACE[agents() - 1]
  const ahead = (by: number) =>
    Array.from({ length: AHEAD }, (_, i) => Math.min(ALL, DONE[DONE.length - 1] + (i + 1) * pace() * by))
  /** Where the line meets the top, counted in days from the first point. */
  const lands = createMemo(() => DONE.length - 1 + (ALL - DONE[DONE.length - 1]) / pace())
  const off = createMemo(() => Math.round(lands() - DUE))
  const today = Date.now()
  const at = (point: number) => today + (point - (DONE.length - 1)) * DAY

  /** A computer's window has room for every piece on its days. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const spans = (car: number) => {
    let before = 0
    return PIECES.filter((p) => p.car === car).map((p) => {
      // What has not started waits for the one before it.
      const from = p.from ?? before + 0.2
      const ends = p.done === p.all ? -2 : Math.max(from, 0) + ((p.all - p.done) * 3.3) / pace()
      before = ends
      return {
        id: p.id,
        line: p.line,
        from: today + from * DAY,
        to: today + ends * DAY,
        label: p.name,
        parts: [
          { state: 'done' as const, value: p.done },
          { state: 'todo' as const, value: p.all - p.done },
        ],
        note: ends > 4.5 ? `${plural(Math.round(ends - 4), 'day')} late` : undefined,
        noteTone: 'attention' as const,
      }
    })
  }

  const Small = () => (
    <Scroll weight={1}>
      <Column gap={20} padding={16}>
        <Sentence
          role="title"
          parts={[
            'With',
            {
              id: 'agents',
              text: plural(agents(), 'agent'),
              label: 'Agents at work',
              step: true,
              min: agents() === 1,
              max: agents() === PACE.length,
            },
            'it leaves',
            off() > 0
              ? { text: `${plural(off(), 'day')} late`, tone: 'attention' }
              : { text: off() < 0 ? `${plural(-off(), 'day')} early` : 'on Friday', tone: 'success' },
            '.',
          ]}
          onChange={(_, by) => setAgents((n) => Math.max(1, Math.min(PACE.length, n + by)))}
        />
        <Road
          label={`Due in 4 days, lands in ${Math.round(lands() - DONE.length + 1)}`}
          hue="blue"
          from={at(0)}
          due={at(DUE)}
          lands={at(lands())}
          words={{ now: 'Today', due: 'Friday', lands: off() > 0 ? `+${off()}` : 'Ready' }}
        />
        <Chart
          height={210}
          curve="straight"
          min={0}
          axes
          yLabels={false}
          series={[DONE, DONE.map(() => ALL)]}
          hues={['blue', 'none']}
          tones={[null, 'faint']}
          ahead={[ahead(1), Array.from({ length: AHEAD }, () => ALL)]}
          cone={{ series: 0, low: ahead(0.75), high: ahead(1.25) }}
          marks={[
            { x: DUE, series: 1, kind: 'due', label: 'Friday' },
            ...(lands() < DONE.length - 1 + AHEAD
              ? [
                  {
                    x: lands(),
                    series: 1,
                    kind: 'lands' as const,
                    tone: off() > 0 ? ('attention' as const) : ('success' as const),
                  },
                ]
              : []),
          ]}
          endLabels={['26 done']}
          ticks={[
            { x: 0, label: 'Last week' },
            { x: DONE.length - 1, label: 'Today' },
            { x: DONE.length + 7, label: 'Next week' },
          ]}
          a11yLabel="26 of 40 done, and the way ahead"
        />
        <Column gap={10}>
          <For each={CARS}>
            {(car) => (
              <Card gap={10}>
                <Row justify="spaceBetween">
                  <Text role="strong">{car.name}</Text>
                  <Text role="small" tone="muted">{`${car.done} of ${car.all}`}</Text>
                </Row>
                <Blocks
                  label={`${car.done} of ${car.all} done`}
                  hue={car.hue}
                  items={Array.from({ length: car.all }, (_, i) => ({
                    state: i < car.done ? 'done' : i < car.done + car.doing ? 'doing' : 'todo',
                    live: i >= car.done && i < car.done + Math.min(car.doing, agents()),
                  }))}
                />
                <Text role="small" tone="muted">
                  {car.needs}
                </Text>
              </Card>
            )}
          </For>
        </Column>
      </Column>
    </Scroll>
  )

  const Large = () => (
    <Scroll weight={1}>
      <Column height={tall() + (roomy() ? 0 : 60)} gap={16} padding={16}>
        <Row gap={24} align="end">
          <Column weight={1}>
            <Sentence
              role="display"
              parts={[
                'With',
                {
                  id: 'agents',
                  text: plural(agents(), 'agent'),
                  label: 'Agents at work',
                  step: true,
                  min: agents() === 1,
                  max: agents() === PACE.length,
                },
                'it leaves',
                off() > 0
                  ? { text: `${plural(off(), 'day')} late`, tone: 'attention' }
                  : { text: off() < 0 ? `${plural(-off(), 'day')} early` : 'on Friday', tone: 'success' },
                '.',
              ]}
              onChange={(_, by) => setAgents((n) => Math.max(1, Math.min(PACE.length, n + by)))}
            />
          </Column>
        </Row>
        <Timeline
          now
          nowLabel="Today"
          labelWidth={roomy() ? 240 : 186}
          from={today - 9 * DAY}
          to={today + 15 * DAY}
          highlights={[{ at: today + 4 * DAY, for: DAY, tone: 'success', label: 'Friday' }]}
          tracks={CARS.map((car, i) => ({
            id: car.name,
            label: car.name,
            hue: car.hue,
            end: `${Math.round((car.done / car.all) * 100)}%`,
            detail: car.needs,
            spans: spans(i),
          }))}
        />
        <Row weight={1} gap={24} align="stretch">
          <Column weight={1}>
            <Chart
              weight={1}
              curve="straight"
              min={0}
              axes
              yLabels={false}
              series={[DONE, DONE.map(() => ALL)]}
              hues={['blue', 'none']}
              tones={[null, 'faint']}
              ahead={[ahead(1), Array.from({ length: AHEAD }, () => ALL)]}
              cone={{ series: 0, low: ahead(0.75), high: ahead(1.25) }}
              marks={[
                { x: DUE, series: 1, kind: 'due', label: 'Friday' },
                ...(lands() < DONE.length - 1 + AHEAD
                  ? [
                      {
                        x: lands(),
                        series: 1,
                        kind: 'lands' as const,
                        tone: off() > 0 ? ('attention' as const) : ('success' as const),
                      },
                    ]
                  : []),
              ]}
              endLabels={['26 done']}
              ticks={[
                { x: 0, label: 'Last week' },
                { x: DONE.length - 1, label: 'Today' },
                { x: DONE.length + 7, label: 'Next week' },
              ]}
              a11yLabel="26 of 40 done, and the way ahead"
            />
          </Column>
          <Column width={roomy() ? 300 : 238} gap={8} justify="end">
            <Row gap={8} align="end">
              <Text role="display" size={56}>
                26
              </Text>
              <Text tone="muted" padding={[0, 0, 10, 0]}>
                {`of ${ALL}, ${pace()} a day`}
              </Text>
            </Row>
            <Blocks
              size="square"
              side={22}
              label="26 of 40 done"
              items={CARS.flatMap((car) =>
                Array.from({ length: car.all }, (_, i) => ({
                  state:
                    i < car.done
                      ? ('done' as const)
                      : i < car.done + car.doing
                        ? ('doing' as const)
                        : ('todo' as const),
                  hue: car.hue,
                })),
              )}
            />
          </Column>
        </Row>
      </Column>
    </Scroll>
  )

  return (
    <Page title="Release train" subtitle="Version 9, leaves on Friday">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
