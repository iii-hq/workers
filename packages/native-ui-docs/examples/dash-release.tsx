/**
 * Will it leave on Friday? The answer is a sentence with a number to step:
 * one more agent moves the day it lands, on the line, on the road and in the
 * words. Under it, what each piece still needs.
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
  Page,
  Road,
  Row,
  Scroll,
  Sentence,
  Text,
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

  return (
    <Page title="Release train" subtitle="Version 9, leaves on Friday">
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
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
