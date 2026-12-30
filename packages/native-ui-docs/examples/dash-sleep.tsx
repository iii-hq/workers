/**
 * A night on four lines: awake, dreaming, light and deep. The score is the
 * whole of it, an arc for each thing it is made of. A press on a stretch says
 * what it was, and the month before stands behind last night.
 */
import {
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  defineApp,
  type Hue,
  Page,
  Ring,
  Row,
  Scroll,
  Stat,
  Text,
  Timeline,
} from '@iii-dev/native-ui'

const MIN = 60_000
type Stage = 'awake' | 'dream' | 'light' | 'deep'

const STAGES: { id: Stage; label: string; hue: Hue }[] = [
  { id: 'awake', label: 'Awake', hue: 'amber' },
  { id: 'dream', label: 'Dreaming', hue: 'rose' },
  { id: 'light', label: 'Light', hue: 'blue' },
  { id: 'deep', label: 'Deep', hue: 'purple' },
]
/** The night in order, minutes each. */
const NIGHT: [Stage, number][] = [
  ['awake', 9],
  ['light', 24],
  ['deep', 52],
  ['light', 31],
  ['dream', 18],
  ['light', 22],
  ['deep', 41],
  ['light', 36],
  ['awake', 6],
  ['light', 19],
  ['dream', 34],
  ['light', 27],
  ['deep', 16],
  ['light', 30],
  ['dream', 47],
  ['light', 21],
  ['awake', 4],
]
const MONTH = [
  71, 64, 78, 80, 59, 74, 77, 82, 69, 73, 66, 79, 81, 75, 62, 70, 84, 76, 72, 68, 80, 77, 58, 74, 79, 83, 71, 76, 73,
]

const sum = (stage: Stage) => NIGHT.filter(([s]) => s === stage).reduce((n, [, m]) => n + m, 0)
const long = (min: number) => `${Math.floor(min / 60)} h ${String(min % 60).padStart(2, '0')}`

function Root() {
  const day = 86_400_000
  /** 23:20 of the night before. */
  const from = (Math.floor(Date.now() / day) - 1) * day - 40 * MIN
  const parts = createMemo(() => {
    let at = from
    return NIGHT.map(([stage, min], i) => {
      const start = at
      at += min * MIN
      return { id: `${stage}-${i}`, stage, min, at: start }
    })
  })
  const all = NIGHT.reduce((n, [, m]) => n + m, 0)
  const asleep = all - sum('awake')
  const [picked, setPicked] = createSignal<string | null>(null)
  const [arc, setArc] = createSignal<string | null>(null)
  const chosen = createMemo(() => parts().find((p) => p.id === picked()))

  const arcs = [
    { id: 'long', label: 'Long enough', score: 92 },
    { id: 'deep', label: 'Deep enough', score: 88 },
    { id: 'calm', label: 'Few times awake', score: 81 },
    { id: 'heart', label: 'A slow heart', score: 74 },
  ]
  const one = () => arcs.find((a) => a.id === arc())

  return (
    <Page title="Last night" subtitle="23:20 to 06:37">
      <Scroll weight={1}>
        <Column gap={18} padding={16}>
          <Column align="center" gap={10}>
            <Ring
              label="Slept well, 86 of 100"
              size={216}
              hue="purple"
              parts={[{ state: 'done', value: one()?.score ?? 86 }]}
              total={100}
              arcs={arcs.map((a) => ({
                id: a.id,
                label: `${a.label}, ${a.score}`,
                parts: [{ state: 'done', value: a.score }],
                total: 100,
              }))}
              text={String(one()?.score ?? 86)}
              detail={one()?.label ?? 'You slept well'}
              selected={arc()}
              onSelect={setArc}
            />
          </Column>
          <Card gap={12}>
            <Row justify="spaceBetween">
              <Text role="strong">{long(asleep)}</Text>
              <Text role="small" tone="muted">
                {chosen()
                  ? `${STAGES.find((s) => s.id === chosen()?.stage)?.label}, ${chosen()?.min} minutes`
                  : 'Press a stretch'}
              </Text>
            </Row>
            <Timeline
              dense
              zone="UTC"
              labelWidth={92}
              from={from}
              to={from + all * MIN}
              selected={chosen()?.stage}
              onSelect={(_, mark) => setPicked(mark ?? null)}
              tracks={STAGES.map((s) => ({
                id: s.id,
                label: s.label,
                hue: s.hue,
                detail: long(sum(s.id)),
                marks: parts()
                  .filter((p) => p.stage === s.id)
                  .map((p) => ({ id: p.id, at: p.at, for: p.min * MIN })),
              }))}
            />
          </Card>
          <Card gap={8}>
            <Row justify="spaceBetween">
              <Text role="strong">Thirty nights</Text>
              <Text role="small" tone="success">
                Your best one
              </Text>
            </Row>
            <Chart
              kind="bar"
              height={104}
              series={[...MONTH, 86]}
              hues={['purple']}
              highlight={MONTH.length}
              min={0}
              a11yLabel="The score of each night, last night the best"
            />
          </Card>
          <Row gap={12} align="stretch">
            <Stat
              weight={1}
              label="Heart"
              value="48"
              unit="bpm"
              hue="rose"
              series={[58, 56, 55, 52, 50, 49, 48, 48, 49, 51, 55]}
            />
            <Stat
              weight={1}
              label="Room"
              value="18.4"
              unit="°C"
              hue="blue"
              series={[20.1, 19.6, 19.2, 18.9, 18.6, 18.4, 18.4, 18.5]}
            />
          </Row>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
