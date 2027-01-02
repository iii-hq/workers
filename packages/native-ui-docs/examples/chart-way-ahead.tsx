/**
 * On a line `ahead` is where it goes from here, dashed, and `cone` how sure
 * that is. `marks` stand on a line at a point, or between two: the day it is
 * due, the day it lands. A Sentence with a number to step asks the question.
 */
import { Chart, Column, createSignal, defineApp, Page, Scroll, Sentence } from '@iii-dev/native-ui'

const DONE = [0, 2, 3, 6, 9, 11, 14, 17, 20, 24]
const ALL = 44
/** Tickets done in three days, with 1 agent, with 2… */
const PACE = [1, 1.8, 2.6, 3.4, 4, 4.4]
const AHEAD = 10
/** The point that stands for the day it is due. */
const DUE = 14

function Root() {
  const [agents, setAgents] = createSignal(4)
  const pace = () => PACE[agents() - 1] ?? 1
  const ahead = (by: number) =>
    Array.from({ length: AHEAD }, (_, i) => Math.min(ALL, 24 + Math.round((i + 1) * pace() * by)))
  /** Where the line meets the top, in points. */
  const lands = () => DONE.length - 1 + (ALL - 24) / pace()
  const off = () => Math.round((lands() - DUE) * 3)
  const inView = () => lands() <= DONE.length - 1 + AHEAD
  return (
    <Page title="Will it land on time?">
      <Scroll weight={1}>
        <Column gap={18} padding={16}>
          <Sentence
            parts={[
              'With',
              {
                id: 'agents',
                text: agents() === 1 ? '1 agent' : `${agents()} agents`,
                label: 'Agents at work',
                step: true,
                min: agents() <= 1,
                max: agents() >= PACE.length,
              },
              'it lands',
              off() > 0
                ? { text: `${off()} days late`, tone: 'attention' }
                : { text: off() < 0 ? `${-off()} days early` : 'on the day', tone: 'success' },
              '.',
            ]}
            onChange={(_, by) => setAgents((n) => n + by)}
          />
          <Chart
            kind="line"
            height={220}
            curve="straight"
            min={0}
            axes
            yLabels={false}
            series={[DONE, DONE.map(() => ALL)]}
            hues={['blue', 'none']}
            tones={[null, 'secondary']}
            ahead={[ahead(1), Array.from({ length: AHEAD }, () => ALL)]}
            cone={{ series: 0, low: ahead(0.8), high: ahead(1.2) }}
            marks={[
              { x: DUE, series: 1, kind: 'due', label: 'Due' },
              ...(inView()
                ? [
                    {
                      x: lands(),
                      series: 1,
                      kind: 'lands' as const,
                      tone: off() > 0 ? ('attention' as const) : ('success' as const),
                      label: 'Lands',
                    },
                  ]
                : []),
            ]}
            endLabels={['24 done']}
            ticks={[
              { x: 0, label: 'Nov' },
              { x: 6, label: 'Dec' },
              { x: 16, label: 'Jan' },
            ]}
            a11yLabel="24 of 44 done, and the way ahead"
          />
          <Chart
            kind="bar"
            height={110}
            series={[3, 4, 4, 5, 0, 5, 6, 5]}
            hues={['blue']}
            highlight={7}
            values
            zeros
            a11yLabel="Done each week, this one last"
          />
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
