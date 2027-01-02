/** Catalogue 8, time: a Timeline whose tracks have spans, and a Chart with the way ahead, how sure it is and its days. */
import {
  Button,
  Chart,
  Column,
  createSignal,
  defineApp,
  Page,
  Text,
  Timeline,
  type TimelineSpan,
} from '@iii-dev/native-ui'

const day = (date: number, month = 12) => Date.UTC(month === 1 ? 2027 : 2026, month - 1, date, 12)

const span = (
  id: string,
  label: string,
  from: number,
  due: number,
  more: Partial<TimelineSpan> = {},
): TimelineSpan => ({
  id,
  label,
  from,
  to: due,
  due,
  ...more,
})

function Root() {
  const [picked, setPicked] = createSignal<(string | null)[]>([])
  const [faster, setFaster] = createSignal(false)
  return (
    <Page title="Timeline">
      <Column gap={12}>
        <Timeline
          testTag="time"
          from={day(1)}
          to={day(31, 1)}
          now
          months
          zone="America/Sao_Paulo"
          selected={picked()[0] ?? null}
          onSelect={(track, span, item) => setPicked([track, span, item ?? null])}
          tracks={[
            {
              id: 'web',
              label: 'Webhooks v2',
              n: 1,
              hue: 'teal',
              end: '55%',
              lead: '24 of 44',
              detail: '4 days late',
              detailIcon: 'clock-alert',
              detailTone: 'attention',
              asks: 3,
              parts: [
                { state: 'done', value: 24 },
                { state: 'review', value: 3 },
                { state: 'doing', value: 4 },
              ],
              total: 44,
              spans: [
                span('signed', 'Signed payloads', day(1), day(20), {
                  detail: '7/12',
                  parts: [
                    { state: 'done', value: 7 },
                    { state: 'review', value: 1 },
                    { state: 'doing', value: 3 },
                  ],
                  total: 12,
                  lands: faster() ? day(20) : day(22),
                  note: faster() ? undefined : 'Dec 22, 2 days late',
                  noteTone: 'attention',
                  who: [{ name: 'Claude', icon: 'bot', hue: 'amber' }, { name: 'Ana Prado' }],
                }),
                span('audit', 'Security audit', day(7), day(30), {
                  lands: day(28),
                  items: [
                    { state: 'done', id: 'KAN-31', label: 'Scope of the audit' },
                    { state: 'doing', id: 'KAN-33', live: true, who: { name: 'Claude', icon: 'bot' } },
                    { state: 'todo', id: 'KAN-36', label: 'Choose the audit firm', ask: true },
                    { state: 'todo' },
                  ],
                }),
              ],
            },
            {
              id: 'docs',
              label: 'Docs site',
              spans: [{ id: 'all', open: true, from: day(3), note: 'No milestones yet' }],
              marks: [{ at: day(10), id: 'release' }],
            },
            {
              id: 'nightly',
              label: 'Nightly run',
              marks: [{ at: day(12), for: 3_600_000, id: 'run', state: 'failed' }],
            },
          ]}
        />
        <Text testTag="said">{picked().join(' ')}</Text>
        <Chart
          testTag="burnup"
          a11yLabel="Webhooks v2, tickets done"
          kind="line"
          series={[
            [0, 4, 9, 14, 24],
            [0, 8, 16, 24, 32],
          ]}
          ahead={[faster() ? [34, 44, 44] : [30, 37, 44], [40, 44, 44]]}
          tones={[null, 'attention']}
          hues={['teal']}
          cone={{ series: 0, low: [27, 32, 38], high: [33, 42, 44] }}
          marks={[
            { x: 6.5, series: 1, kind: 'due', label: 'Due Jan 5' },
            { x: 7, kind: 'lands', tone: 'attention', label: 'Lands Jan 9' },
          ]}
          endLabels={[null, 'Plan']}
          ticks={[
            { x: 0, label: 'Nov' },
            { x: 4, label: 'Dec' },
            { x: 7, label: 'Jan' },
          ]}
          yLabels={false}
          axes
          height={180}
          onSelect={(i) => setPicked([String(i)])}
        />
        <Chart
          testTag="pace"
          a11yLabel="Tickets done, week by week"
          kind="bar"
          series={[3, 5, 4, 8]}
          labels={['Nov 23', 'Nov 30', 'Dec 7', 'Dec 14']}
          highlight={3}
          values
          height={96}
        />
        <Button testTag="faster" text="Add an agent" onPress={() => setFaster(true)} />
      </Column>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
