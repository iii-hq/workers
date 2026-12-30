/**
 * A night on four lines: awake, dreaming, light and deep. The score is the
 * whole of it, an arc for each thing it is made of. A press on a stretch says
 * what it was, and the month before stands behind last night: a bar each on
 * a phone, a square an hour in a larger window.
 */
import {
  Blocks,
  Card,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineApp,
  For,
  type Hue,
  iii,
  Page,
  Ring,
  Row,
  Scroll,
  Show,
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

const CLOCK = ['22', '23', '00', '01', '02', '03', '04', '05', '06', '07']
const BEST = 86
const NIGHTS = [...MONTH, BEST]
/** What a night was in each hour, awake, light or deep: a good one starts early and ends late. */
const depth = (night: number, hour: number) => {
  const good = (NIGHTS[night] - 50) / 40
  const early = 1.9 - good + ((night * 7) % 5) / 5
  const late = 6.2 + good * 1.6 + ((night * 3) % 4) / 5
  if (hour < early || hour > late) return 'todo'
  const wave = Math.cos((hour - early) * 2.3 + ((night * 13) % 11) / 4)
  return wave * 0.5 + good * 0.7 - hour * 0.09 > 0 ? 'done' : 'review'
}
const plural = (nights: number) => `${nights} night${nights === 1 ? '' : 's'}`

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

  /** A computer's window has room for the whole month, an hour a square. */
  const large = () => iii.env.width >= 720
  const roomy = () => iii.env.width >= 1000
  const tall = () => Math.max(620, iii.env.height - 57)
  const [night, setNight] = createSignal(NIGHTS.length - 1)

  const Small = () => (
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
  )

  const Large = () => (
    <Scroll weight={1}>
      <Row height={tall() + (roomy() ? 0 : 60)} gap={roomy() ? 28 : 20} padding={16} align="stretch">
        <Column width={roomy() ? 270 : 210} gap={14}>
          <Column align="center">
            <Ring
              label="Slept well, 86 of 100"
              size={roomy() ? 250 : 206}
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
          <Column gap={0}>
            <For each={arcs}>
              {(a) => (
                <Column gap={0}>
                  <Divider />
                  <Row height={38}>
                    <Text
                      weight={1}
                      maxLines={1}
                      role={arc() === a.id ? 'strong' : 'body'}
                      onPress={() => setArc(a.id)}
                    >
                      {a.label}
                    </Text>
                    <Text role="strong">{String(a.score)}</Text>
                  </Row>
                </Column>
              )}
            </For>
          </Column>
          <Row weight={1} gap={12} align="end">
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
        <Column weight={1} gap={16}>
          <Row justify="spaceBetween" align="end">
            <Text role="display" size={56}>
              {long(asleep)}
            </Text>
            <Text tone="muted" padding={[0, 0, 8, 0]}>
              {chosen()
                ? `${STAGES.find((s) => s.id === chosen()?.stage)?.label}, ${chosen()?.min} minutes`
                : 'Press a stretch of the night'}
            </Text>
          </Row>
          <Timeline
            zone="UTC"
            labelWidth={110}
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
          <Row justify="spaceBetween">
            <Text role="strong">Thirty nights: awake, light, deep</Text>
            <Text role="small" tone={night() === NIGHTS.length - 1 ? 'success' : 'muted'}>
              {night() === NIGHTS.length - 1
                ? 'Last night, your best one'
                : `${plural(NIGHTS.length - 1 - night())} ago, ${NIGHTS[night()]} of 100`}
            </Text>
          </Row>
          <Column weight={1} gap={4}>
            <For each={CLOCK}>
              {(h, hour) => (
                <Row weight={1} gap={10}>
                  <Text role="codeSmall" tone="muted" width={40}>
                    {`${h}:00`}
                  </Text>
                  <Blocks
                    weight={1}
                    height={Math.max(12, Math.floor((tall() - (roomy() ? 446 : 440)) / CLOCK.length))}
                    hue="purple"
                    label={`At ${h}:00, thirty nights`}
                    selected={`${night()}`}
                    onSelect={(id) => setNight(Number(id))}
                    items={NIGHTS.map((_, n) => ({
                      id: String(n),
                      state: depth(n, hour()),
                      label: `Night ${n + 1}, ${h}:00`,
                    }))}
                  />
                </Row>
              )}
            </For>
          </Column>
        </Column>
      </Row>
    </Scroll>
  )

  return (
    <Page title="Last night" subtitle="23:20 to 06:37">
      <Show when={large()} fallback={<Small />}>
        <Large />
      </Show>
    </Page>
  )
}

defineApp({ catalog: 8, pages: { root: Root } })
