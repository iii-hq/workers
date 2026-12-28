/** A page per piece of catalogue 8 with every state it has, the long, the empty and the hostile ones too. */
import {
  type Block,
  type BlockState,
  Blocks,
  Card,
  Chart,
  Column,
  createList,
  createSignal,
  For,
  HeatGrid,
  type Hue,
  type JSX,
  Lanes,
  List,
  ListRow,
  Meter,
  Page,
  Pin,
  Ring,
  type RingArc,
  Road,
  Row,
  Scroll,
  Sentence,
  Slider,
  Spine,
  Text,
  Tiles,
  type TilesLayout,
  Timeline,
  type TimelineSpan,
  type TimelineSpanTrack,
  type TimelineTrack,
} from '@iii-dev/native-ui'
import { arcsOf, blocksOf, dateOf, dayOf, MOBILE, PROJECTS, parts, partsOf, percentOf, WEBHOOKS, WHO } from './acme'
import { pulseCells } from './boards'
import { Acts, Section, Sheet, useNow } from './shared'

const HUES: Hue[] = ['blue', 'purple', 'teal', 'green', 'amber', 'rose', 'none']
const STATES: BlockState[] = ['done', 'review', 'doing', 'todo']
const LONG = 'A name that nobody shortened, because nobody ever reads how long the names they write are'

// ── Ring ────────────────────────────────────────────────────────────────────

const steps = (n: number, done: number): RingArc[] =>
  Array.from({ length: n }, (_, i) => ({
    id: `s${i}`,
    n: i + 1,
    label: `Step ${i + 1}`,
    parts: i < done ? parts(1) : i === done ? parts(0, 0, 1) : parts(0, 0, 0, 1),
  }))

export function RingPage() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const [last, setLast] = createSignal('none')
  const [done, setDone] = createSignal(24)
  const [arcs, setArcs] = createSignal<RingArc[]>(arcsOf(WEBHOOKS))
  const pick = (id: string | null) => {
    setPicked(id)
    setLast(`select ${id}`)
  }
  const Small = (props: { tag: string; says: string; children: JSX.Element }) => (
    <Column gap={6} align="center" width={104}>
      {props.children}
      <Text testTag={props.tag} role="small" tone="muted" align="center">
        {props.says}
      </Text>
    </Column>
  )
  return (
    <Sheet title="Ring" tag="rg" last={last()}>
      <Section title="PICKED, AND CHANGED">
        <Acts
          tag="rg"
          acts={[
            ['more', 'One more done', () => setDone((n) => Math.min(44, n + 5))],
            ['less', 'Fewer', () => setDone((n) => Math.max(0, n - 5))],
            ['steps', 'Six steps', () => setArcs(steps(6, 3))],
            ['milestones', 'Milestones', () => setArcs(arcsOf(WEBHOOKS))],
            ['none', 'No arcs', () => setArcs([])],
            ['clear', 'All of it', () => pick(null)],
          ]}
        />
        <Row gap={24} wrap>
          <Ring
            testTag="rg-ring"
            label="Webhooks v2"
            size={285}
            hue="blue"
            parts={parts(done(), Math.min(3, 44 - done()), Math.min(4, Math.max(0, 41 - done())))}
            total={44}
            arcs={arcs()}
            text={String(Math.round((done() / 44) * 100))}
            unit="%"
            detail={`${done()} of 44 done`}
            numbers
            selected={picked()}
            onSelect={pick}
          />
          <Ring
            testTag="rg-184"
            label="Webhooks v2"
            size={184}
            hue="blue"
            parts={partsOf(WEBHOOKS)}
            arcs={arcsOf(WEBHOOKS)}
            text="55"
            unit="%"
            detail="24 of 44"
            numbers
            selected={picked()}
            onSelect={pick}
          />
        </Row>
      </Section>
      <Section title="EVERY PROJECT, 96">
        <Row gap={16} wrap>
          <For each={PROJECTS}>
            {(p) => (
              <Small tag={`rg-${p.id}`} says={p.name}>
                <Ring
                  label={p.name}
                  parts={partsOf(p)}
                  arcs={arcsOf(p)}
                  hue={p.hue}
                  text={String(percentOf(p))}
                  unit="%"
                />
              </Small>
            )}
          </For>
        </Row>
      </Section>
      <Section title="FROM 24 TO 112">
        <Row gap={16} wrap>
          <For each={[24, 32, 44, 56, 72, 112]}>
            {(z) => (
              <Ring
                testTag={`rg-z${z}`}
                label={`${z} wide`}
                size={z}
                parts={partsOf(MOBILE)}
                arcs={arcsOf(MOBILE)}
                hue="teal"
                text="81"
                unit="%"
                detail="35 of 43"
              />
            )}
          </For>
        </Row>
      </Section>
      <Section title="WHAT A WHOLE CAN BE">
        <Row gap={16} wrap>
          <Small tag="rg-nothing" says="Nothing done">
            <Ring label="Nothing done" hue="blue" parts={parts(0, 0, 0, 9)} arcs={steps(3, -1)} text="0" unit="%" />
          </Small>
          <Small tag="rg-empty" says="Nothing at all">
            <Ring label="Nothing at all" hue="blue" text="0" />
          </Small>
          <Small tag="rg-all" says="All of it">
            <Ring label="All of it" hue="green" parts={parts(9)} arcs={steps(3, 3)} text="9" unit="/9" />
          </Small>
          <Small tag="rg-one" says="1 of 400">
            <Ring label="1 of 400" hue="blue" parts={parts(1, 0, 0, 399)} arcs={[]} text="0" unit="%" />
          </Small>
          <Small tag="rg-inside" says="No outside">
            <Ring label="No outside" hue="purple" parts={parts(5, 2, 2, 3)} text="5" unit="/12" />
          </Small>
          <Small tag="rg-single" says="One arc">
            <Ring
              label="One arc"
              hue="blue"
              parts={parts(7, 1, 3, 1)}
              arcs={arcsOf(WEBHOOKS).slice(1, 2)}
              text="7"
              unit="/12"
            />
          </Small>
          <Small tag="rg-waits" says="A step waits">
            <Ring
              label="Step 5 of 6 waits for you"
              hue="blue"
              parts={parts(4, 0, 0, 1)}
              arcs={steps(6, 4).map((a, i) => (i === 4 ? { ...a, tone: 'attention' } : a))}
              text="4"
              unit="/5"
            />
          </Small>
        </Row>
      </Section>
      <Section title="TOO MANY, TOO LONG, TOO SMALL">
        <Row gap={16} wrap>
          <Ring
            testTag="rg-24"
            label="24 steps"
            size={184}
            hue="teal"
            parts={parts(9, 0, 1, 14)}
            arcs={steps(24, 9)}
            text="9"
            unit="/24"
            numbers
          />
          <Ring
            testTag="rg-30"
            label="30 steps, 24 drawn"
            size={184}
            hue="rose"
            parts={parts(9, 0, 1, 20)}
            arcs={steps(30, 9)}
            text="9"
            unit="/30"
            numbers
          />
          <Ring
            testTag="rg-dots"
            label="Four that are too small to have a length"
            size={184}
            hue="blue"
            parts={parts(30, 2, 2, 370)}
            arcs={['a', 'b', 'c', 'd', 'e'].map((id, i) => ({
              id,
              n: i + 1,
              label: id,
              value: i ? 1 : 400,
              parts: i % 2 ? parts(1) : parts(3, 1),
            }))}
            text="7"
            unit="%"
            numbers
          />
          <Ring
            testTag="rg-long"
            label="A long number"
            size={112}
            hue="blue"
            parts={parts(1204, 0, 0, 1106)}
            arcs={[]}
            text="1,204"
            unit="/2,310"
            detail="done since the first of November"
          />
        </Row>
      </Section>
      <Section title="IN A BOX OF ITS OWN: AS WIDE AS THE SHORTER SIDE">
        <Row gap={16} align="stretch" height={120}>
          <Card weight={1}>
            <Ring testTag="rg-low" label="In a low box" weight={1} hue="amber" parts={parts(3, 1, 1, 2)} text="3" />
          </Card>
          <Card width={80}>
            <Ring
              testTag="rg-narrow"
              label="In a narrow box"
              weight={1}
              hue="amber"
              parts={parts(3, 1, 1, 2)}
              text="3"
            />
          </Card>
        </Row>
      </Section>
    </Sheet>
  )
}

// ── Road ────────────────────────────────────────────────────────────────────

export function RoadPage() {
  const now = useNow()
  const [lands, setLands] = createSignal(7)
  const day = (n: number) => dayOf(now, n)
  const words = (due: number | null, at: number | null) => ({
    now: 'Today',
    ...(due !== null && { due: `Due ${dateOf(day(due))}` }),
    ...(at !== null && { lands: `Lands ${dateOf(day(at))}` }),
  })
  const road = (tag: string, from: number | null, due: number | null, at: number | null, hue: Hue = 'blue') => (
    <Road
      testTag={`rd-${tag}`}
      label={tag}
      hue={hue}
      from={from === null ? undefined : day(from)}
      due={due === null ? undefined : day(due)}
      lands={at === null ? undefined : day(at)}
      words={words(due, at)}
    />
  )
  return (
    <Sheet title="Road" tag="rd" last={`lands ${dateOf(day(lands()))}`}>
      <Section title="A DAY AT A TIME">
        <Acts
          tag="rd"
          acts={[
            ['sooner', 'A day sooner', () => setLands((n) => n - 1)],
            ['later', 'A day later', () => setLands((n) => n + 1)],
          ]}
        />
        <Road
          testTag="rd-road"
          label="Moves"
          hue="blue"
          from={day(-14)}
          due={day(5)}
          lands={day(lands())}
          words={{ ...words(5, 0), lands: `Lands ${dateOf(day(lands()))}` }}
        />
      </Section>
      <Section title="EARLY">{road('early', -8, 15, 13)}</Section>
      <Section title="ON THE DAY: THE DIAMOND STANDS FOR BOTH">{road('same', -8, 15, 15, 'teal')}</Section>
      <Section title="PAST DUE, STILL GOING">{road('past', -20, -3, 4)}</Section>
      <Section title="PAST BOTH">{road('over', -20, -9, -5, 'purple')}</Section>
      <Section title="NOT BEGUN">{road('ahead', 4, 20, 24, 'rose')}</Section>
      <Section title="NO DAY TO BE LATE FOR">{road('no-due', -8, null, 12)}</Section>
      <Section title="NOBODY KNOWS WHEN IT LANDS">{road('no-lands', -8, 12, null)}</Section>
      <Section title="NOTHING BUT A START">{road('start', -8, null, null, 'none')}</Section>
      <Section title="WITHOUT WORDS, AND IN 120">
        <Road testTag="rd-bare" label="Without words" hue="blue" from={day(-14)} due={day(5)} lands={day(7)} />
        <Row>
          <Road
            testTag="rd-narrow"
            label="In 120"
            width={120}
            hue="blue"
            from={day(-14)}
            due={day(5)}
            lands={day(7)}
            words={words(5, 7)}
          />
        </Row>
      </Section>
    </Sheet>
  )
}

// ── Blocks ──────────────────────────────────────────────────────────────────

const EACH: Block[] = [
  { id: 'done', state: 'done', label: 'Done' },
  { id: 'review', state: 'review', label: 'In review' },
  { id: 'asks', state: 'review', ask: true, label: 'Waits for you' },
  { id: 'doing', state: 'doing', label: 'In progress' },
  { id: 'live', state: 'doing', live: true, label: 'Somebody is on it' },
  { id: 'todo', state: 'todo', label: 'To do' },
  { state: 'past' },
]

export function BlocksPage() {
  const [picked, setPicked] = createSignal<string | null>(null)
  const props = { items: EACH, onSelect: setPicked }
  return (
    <Sheet title="Blocks" tag="bk" last={`select ${picked()}`}>
      <Section title="EVERY STATE: SQUARE, LINE, TILE">
        <Blocks testTag="bk-square" label="Square" size="square" hue="blue" {...props} selected={picked()} />
        <Blocks testTag="bk-line" label="Line" hue="blue" {...props} selected={picked()} />
        <Blocks testTag="bk-tile" label="Tile" size="tile" hue="blue" {...props} selected={picked()} />
      </Section>
      <Section title="IN THE INK: LINE AND TILE OF CATALOGUE 7, AND A SQUARE">
        <Blocks label="Line" {...props} selected={picked()} />
        <Blocks label="Square" size="square" {...props} selected={picked()} />
      </Section>
      <Section title="EVERY HUE">
        <For each={HUES}>
          {(hue) => (
            <Blocks
              testTag={`bk-${hue}`}
              label={hue}
              size="square"
              hue={hue}
              items={STATES.map((state) => ({ state }))}
            />
          )}
        </For>
      </Section>
      <Section title="FROM 6 TO 64">
        <For each={[6, 10, 16, 20, 30, 64]}>
          {(side) => (
            <Blocks
              testTag={`bk-${side}`}
              label={`${side}`}
              size="square"
              side={side}
              hue="teal"
              items={EACH.slice(0, 6)}
            />
          )}
        </For>
      </Section>
      <Section title="MORE THAN A ROW, AND MORE THAN 64">
        <Blocks
          testTag="bk-many"
          label="44 tickets"
          size="square"
          hue="blue"
          items={PROJECTS[0].milestones.flatMap(blocksOf)}
          selected={picked()}
          onSelect={setPicked}
        />
        <Blocks
          testTag="bk-past"
          label="80 tickets"
          size="square"
          hue="rose"
          items={Array.from({ length: 80 }, (_, i) => ({ state: STATES[Math.min(3, Math.floor(i / 20))] }))}
        />
      </Section>
      <Section title="IN 200, SHARED OUT AND CUT">
        <Column width={200} align="stretch" gap={10}>
          <Blocks testTag="bk-200" label="12 in 200" hue="blue" items={blocksOf(WEBHOOKS.milestones[1])} />
          <Blocks testTag="bk-cut" label="40 in 200" hue="blue" items={Array.from({ length: 40 }, () => ({}))} />
          <Blocks
            testTag="bk-wide"
            label="Two of them wider"
            hue="amber"
            items={[{ w: 3 }, {}, { state: 'doing', w: 2, live: true }, { state: 'todo' }]}
          />
        </Column>
      </Section>
    </Sheet>
  )
}

// ── Meter and Pin ───────────────────────────────────────────────────────────

export function MeterPage() {
  return (
    <Sheet title="Meter and Pin">
      <Section title="STATES">
        <Meter
          testTag="mt-states"
          values={[24, 3, 4]}
          max={44}
          states={STATES.slice(0, 3)}
          hues={['blue', 'blue', 'blue']}
        />
        <Meter
          testTag="mt-thin"
          thickness={6}
          values={[24, 3, 4]}
          max={44}
          states={STATES.slice(0, 3)}
          hues={['purple', 'purple', 'purple']}
        />
        <Meter
          testTag="mt-legend"
          legend
          labels={['Done', 'In review', 'In progress', 'To do']}
          values={[24, 3, 4, 13]}
          states={STATES}
          hues={['teal', 'teal', 'teal', 'teal']}
        />
      </Section>
      <Section title="A TONE, AND ONE THAT IS SOLID">
        <Meter
          testTag="mt-tone"
          values={[6, 2, 4]}
          max={16}
          states={['done', null, 'doing']}
          tones={['attention', 'danger', 'attention']}
        />
      </Section>
      <Section title="PINS, 16 TO 40">
        <Row gap={12}>
          <For each={[16, 18, 22, 24, 30, 40]}>
            {(size) => <Pin testTag={`pn-${size}`} n={2} hue="blue" size={size} />}
          </For>
          <Pin testTag="pn-three" n={128} hue="rose" size={18} />
          <Pin testTag="pn-done" n={2} hue="blue" size={18} state="done" />
          <Pin testTag="pn-waiting" n={2} size={30} state="waiting" />
        </Row>
      </Section>
    </Sheet>
  )
}

// ── Timeline with spans ─────────────────────────────────────────────────────

export function SpansPage() {
  const now = useNow()
  const [dense, setDense] = createSignal(false)
  const [months, setMonths] = createSignal(true)
  const [narrow, setNarrow] = createSignal(false)
  const [off, setOff] = createSignal(2)
  const [picked, setPicked] = createSignal<(string | null)[]>([])
  const day = (n: number) => dayOf(now, n)
  const span = (id: string, from: number, due: number, more: Partial<TimelineSpan> = {}): TimelineSpan => ({
    ...{ id, from: day(from), to: day(due), due: day(due), label: 'Signed payloads', detail: '7/12' },
    ...{ parts: parts(7, 1, 3, 1), ...more },
  })
  const track = (
    id: string,
    label: string,
    hue: Hue,
    spans: TimelineSpan[],
    more: Partial<TimelineSpanTrack> = {},
  ): TimelineSpanTrack => ({
    id,
    label,
    hue,
    spans,
    ...more,
  })
  const items = (n: number) =>
    STATES.flatMap((state, i) =>
      Array.from({ length: n }, (_, k) => ({ state, id: `${state}${k}`, ...(i === 1 && !k && { ask: true }) })),
    )
  const tracks = (): (TimelineTrack | TimelineSpanTrack)[] => [
    track(
      'moves',
      'Late, then early',
      'blue',
      [
        span('m', -14, 5, {
          lands: day(5 + off()),
          note: off() > 0 ? `${dateOf(day(5 + off()))}, ${off()} days late` : undefined,
          noteTone: 'attention',
          who: [WHO.be],
        }),
      ],
      { detail: `lands ${dateOf(day(5 + off()))}` },
    ),
    track(
      'lines',
      'Three at once',
      'purple',
      [
        span('a', -30, -10, { parts: parts(1), label: 'All of it is done' }),
        span('b', -14, 12, { label: 'Under way', who: [WHO.be, WHO.qa] }),
        span('c', -3, 30, { parts: parts(0, 0, 0, 1), label: 'Not begun', detail: '0/9', lands: day(36) }),
      ],
      {
        end: '38%',
        parts: parts(19, 2, 5),
        total: 50,
        detail: '8 days late',
        detailTone: 'attention',
        detailIcon: 'triangle-alert',
        asks: 12,
      },
    ),
    track(
      'items',
      'A block each',
      'teal',
      [span('i', -20, 6, { items: items(3), lands: day(12), note: `Lands ${dateOf(day(12))}`, noteTone: 'attention' })],
      { n: 3, lead: '3 of 12', detail: 'On its way', detailTone: 'success' },
    ),
    track('asks', 'The same question', 'teal', [span('j', -6, 16, { items: items(2) })], { n: 4 }),
    track('faces', 'Many people', 'rose', [
      span('f', -10, 24, { who: Object.values(WHO), label: undefined, detail: undefined }),
      span('g', 27, 29, { who: [WHO.be, WHO.qa], label: 'Too short for its words' }),
    ]),
    track('cut', 'Past both ends', 'green', [span('l', -90, -25), span('r', 40, 90, { lands: day(99) })]),
    track('open', 'No end yet', 'none', [
      { id: 'o', open: true, from: day(-20), who: [WHO.pm], label: 'No milestones yet' },
      { id: 'late', open: true, from: day(20) },
    ]),
    track('marks', 'Spans and marks', 'amber', [span('s', -12, 8, { label: 'Load test' })], {
      marks: [
        { id: 'run', at: day(-24), for: 86_400_000 },
        { id: 'bad', at: day(18), state: 'failed' },
      ],
    }),
    {
      id: 'long',
      label: LONG,
      detail: LONG,
      n: 888,
      end: '100%',
      asks: 999,
      hue: 'blue',
      spans: [span('x', -20, 20, { label: LONG, detail: LONG, note: LONG })],
    },
    { id: 'nothing', label: 'Nothing on it', spans: [], note: 'Nothing planned' },
    {
      id: 'old',
      label: 'A schedule',
      hue: 'amber',
      marks: [
        { id: 'r1', at: day(-6), for: 172_800_000 },
        { id: 'r2', at: day(9), for: 172_800_000 },
      ],
    },
  ]
  return (
    <Page
      title="Timeline with spans"
      top={
        <Column gap={8} padding={[8, 16]}>
          <Acts
            tag="sp"
            acts={[
              ['dense', 'Dense', () => setDense((v) => !v)],
              ['months', 'Months', () => setMonths((v) => !v)],
              ['narrow', 'Narrow', () => setNarrow((v) => !v)],
              ['later', 'Later', () => setOff((n) => n + 3)],
              ['sooner', 'Sooner', () => setOff((n) => n - 3)],
            ]}
          />
          <Text testTag="sp-last" role="code" tone="secondary">
            {`select ${picked().join(' ')}`}
          </Text>
        </Column>
      }
    >
      <Scroll weight={1}>
        <Row padding={16}>
          <Timeline
            testTag="sp-time"
            width={narrow() ? 361 : undefined}
            weight={narrow() ? undefined : 1}
            from={day(-39)}
            to={day(54)}
            zone="Etc/UTC"
            now
            dense={dense()}
            months={months()}
            tracks={tracks()}
            highlights={[{ at: day(4), for: 86_400_000 * 3, tone: 'attention', label: 'Two land together' }]}
            selected={picked()[0]}
            onSelect={(...args) => setPicked(args.map((a) => a ?? null))}
          />
        </Row>
      </Scroll>
    </Page>
  )
}

// ── Chart ───────────────────────────────────────────────────────────────────

export function ChartPage() {
  const [x, setX] = createSignal(7.5)
  const [last, setLast] = createSignal('none')
  const said = (name: string) => (i: number) => setLast(`${name} ${i}`)
  const plan = [0, 4, 9, 13, 18, 24]
  return (
    <Sheet title="Chart" tag="ct" last={last()}>
      <Section title="THE WAY AHEAD, HOW SURE IT IS, AND TWO DAYS">
        <Acts
          tag="ct"
          acts={[
            ['sooner', 'Sooner', () => setX((v) => v - 0.75)],
            ['later', 'Later', () => setX((v) => v + 0.75)],
          ]}
        />
        <Chart
          testTag="ct-line"
          kind="line"
          height={200}
          series={[plan, plan.map(() => 40)]}
          hues={['teal', 'none']}
          tones={[null, 'secondary']}
          ahead={[
            [29, 34, 39, 40],
            [40, 40, 40, 40],
          ]}
          cone={{ series: 0, low: [27, 30, 34, 37], high: [32, 38, 40, 40] }}
          marks={[
            { x: 6.5, series: 1, kind: 'due', label: 'Due' },
            { x: x(), series: 1, kind: 'lands', tone: x() > 6.5 ? 'attention' : 'success', label: 'Lands' },
          ]}
          endLabels={['24 done', '40 in all']}
          axes
          min={0}
          labels={['Nov 3', 'Nov 10', 'Nov 17', 'Nov 24', 'Dec 1', 'Dec 8', 'Dec 15', 'Dec 22', 'Dec 29', 'Jan 5']}
          onSelect={said('line')}
        />
      </Section>
      <Section title="AN AREA, WITH A NULL AHEAD AND NAMES FOR ITS MONTHS">
        <Chart
          testTag="ct-area"
          kind="area"
          height={140}
          series={[3, 5, 4, 8, 9]}
          hues={['purple']}
          ahead={[11, null, 13, 14]}
          axes
          yLabels={false}
          ticks={[
            { x: 0, label: 'November' },
            { x: 1, label: 'gone: too near' },
            { x: 4, label: 'December' },
            { x: 8, label: 'January' },
          ]}
          onSelect={said('area')}
        />
      </Section>
      <Section title="BARS: THE ONES THAT WERE, AND THEIR VALUES">
        <Chart
          testTag="ct-bars"
          kind="bar"
          height={140}
          series={[3, 4, 4, 5, 0, 5, 6, 5]}
          hues={['blue']}
          highlight={7}
          values
          onSelect={said('bars')}
        />
        <Chart
          testTag="ct-crowd"
          kind="bar"
          height={60}
          series={Array.from({ length: 60 }, (_, i) => 1000 + ((i * 37) % 900))}
          hues={['rose']}
          highlight={30}
          values
        />
      </Section>
      <Section title="LABELS THAT WOULD TOUCH, AND MARKS PAST THE END">
        <Chart
          testTag="ct-touch"
          kind="line"
          height={120}
          series={[
            [1, 2, 3, 4],
            [1, 2, 3, 4.1],
          ]}
          ahead={[
            [5, 6],
            [5, 6],
          ]}
          endLabels={['Mine', 'Yours']}
          marks={[
            { x: 4, kind: 'due', label: 'The day it is due' },
            { x: 4.3, kind: 'lands', label: 'The day it lands' },
            { x: 9, kind: 'lands', label: 'Never drawn' },
          ]}
        />
      </Section>
    </Sheet>
  )
}

// ── HeatGrid, small ─────────────────────────────────────────────────────────

export function HeatPage() {
  const now = useNow()
  const [cell, setCell] = createSignal<[number, number] | undefined>()
  const grid = (tag: string, more: Partial<Parameters<typeof HeatGrid>[0]> = {}) => (
    <HeatGrid
      testTag={`ht-${tag}`}
      a11yLabel={tag}
      rows={['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun']}
      columns={Array.from({ length: 16 }, (_, i) => `week ${i + 1}`)}
      cells={pulseCells(now)}
      cell={14}
      selected={cell()}
      onSelect={(r, c) => setCell([r, c])}
      {...more}
    />
  )
  return (
    <Sheet title="HeatGrid, small" tag="ht" last={`select ${cell()?.join(' ') ?? 'none'}`}>
      <Section title="IN THE INK, AND IN A HUE">
        {grid('ink', { ink: true })}
        {grid('hue', { hue: 'teal' })}
      </Section>
      <Section title="A HEIGHT OF ITS OWN">{grid('low', { ink: true, height: 80 })}</Section>
      <Section title="IN 160: THE LAST WEEKS">
        <Row>{grid('narrow', { ink: true, width: 160 })}</Row>
      </Section>
      <Section title="CELLS OF 10 AND OF 28">
        {grid('ten', { ink: true, cell: 10 })}
        {grid('large', { hue: 'purple', cell: 28 })}
      </Section>
      <Section title="NOTHING YET">{grid('empty', { cells: [] })}</Section>
    </Sheet>
  )
}

// ── Sentence ────────────────────────────────────────────────────────────────

export function SentencePage() {
  const [agents, setAgents] = createSignal(4)
  const [hours, setHours] = createSignal(8)
  const [last, setLast] = createSignal('none')
  const change = (id: string, by: number) => {
    setLast(`change ${id} ${by}`)
    if (id === 'agents') setAgents((n) => n + by)
    else setHours((n) => n + by)
  }
  return (
    <Sheet title="Sentence that counts" tag="sn" last={last()}>
      <Section title="ONE THAT COUNTS">
        <Sentence
          testTag="sn-one"
          parts={[
            'With',
            {
              id: 'agents',
              text: `${agents()} agents`,
              label: 'Agents at work',
              step: true,
              min: agents() <= 1,
              max: agents() >= 6,
            },
            'it lands on',
            { text: 'Jan 9' },
            ',',
            { text: '4 days late', tone: 'attention' },
            '.',
          ]}
          onChange={change}
          onSelect={(id) => setLast(`select ${id}`)}
        />
      </Section>
      <Section title="TWO, WITH A GAP TO FILL, IN 280">
        <Column width={280}>
          <Sentence
            testTag="sn-two"
            role="strong"
            parts={[
              'Every',
              { id: 'day', text: 'weekday', label: 'day' },
              ',',
              { id: 'agents', text: `${agents()} agents`, step: true, min: agents() <= 1, max: agents() >= 6 },
              'work',
              { id: 'hours', text: `${hours()} hours`, step: true, min: hours() <= 1, max: hours() >= 24 },
              ', and it',
              { text: 'does land', tone: 'success' },
              'on the day.',
            ]}
            active="day"
            onChange={change}
            onSelect={(id) => setLast(`select ${id}`)}
          />
        </Column>
      </Section>
      <Section title="NOBODY LISTENS: NO SIGNS">
        <Sentence
          testTag="sn-still"
          parts={[
            'With',
            { id: 'agents', text: '4 agents', step: true },
            'it is',
            { text: 'late', tone: 'attention' },
            '.',
          ]}
        />
      </Section>
    </Sheet>
  )
}

// ── Tiles ───────────────────────────────────────────────────────────────────

const LAYOUTS: TilesLayout[] = [
  { rows: [{ each: ['a', 'b', 'c', 'd', 'e', 'f', 'g'], min: 150 }] },
  {
    from: 600,
    rows: [
      {
        cells: [
          { w: 2, tiles: ['a'] },
          { tiles: ['b', 'c'], grow: 'b' },
        ],
      },
      { each: ['d', 'e', 'f', 'g'], min: 130 },
    ],
  },
  {
    from: 900,
    rows: [
      {
        cells: [
          { w: 0.575, tiles: ['a'] },
          { w: 0.425, tiles: ['b'] },
        ],
        height: 120,
      },
      { each: ['c', 'd', 'e', 'f', 'g'], min: 150, grow: true },
    ],
  },
]
const NAMES = ['a', 'b', 'c', 'd', 'e', 'f', 'g']

/** A board whose width is in the person's hand: the tiles move when another layout holds. */
export function TilesPage() {
  const [width, setWidth] = createSignal(960)
  const [tall, setTall] = createSignal(false)
  const [turned, setTurned] = createSignal(false)
  const [names, setNames] = createSignal(NAMES)
  const ids = () => (turned() ? [...names()].reverse() : names())
  return (
    <Page
      title="Tiles"
      top={
        <Column gap={8} padding={[8, 16]}>
          <Acts
            tag="ti"
            acts={[
              ['phone', 'Phone', () => setWidth(361)],
              ['tablet', 'Tablet', () => setWidth(720)],
              ['computer', 'Computer', () => setWidth(960)],
              ['tall', 'A height', () => setTall((v) => !v)],
              ['turn', 'Other names', () => setTurned((v) => !v)],
              ['less', 'One less', () => setNames((all) => all.slice(0, -1))],
              ['all', 'All of them', () => setNames(NAMES)],
            ]}
          />
          <Slider testTag="ti-width" value={width()} min={240} max={1200} onChange={setWidth} />
          <Text testTag="ti-last" role="code" tone="secondary">{`${width()} wide`}</Text>
        </Column>
      }
    >
      <Scroll weight={1} axis="horizontal">
        <Column padding={16} alignSelf="start">
          <Tiles testTag="tiles" width={width()} height={tall() ? 460 : undefined} ids={ids()} layouts={LAYOUTS}>
            <For each={names()}>
              {(name, i) => (
                <Card testTag={`tile-${name}`}>
                  <Text role="heading">{name.toUpperCase()}</Text>
                  <Text role="small" tone="muted">
                    {i() % 3 === 1 ? LONG : 'A tile'}
                  </Text>
                </Card>
              )}
            </For>
          </Tiles>
        </Column>
      </Scroll>
    </Page>
  )
}

/** A Tiles that nobody laid out, one with names no child has, and as many tiles as there may be. */
export function TilesOddPage() {
  const tile = (text: string) => (
    <Card>
      <Text role="small">{text}</Text>
    </Card>
  )
  return (
    <Sheet title="Tiles, the odd ones">
      <Section title="NO LAYOUTS: ONE UNDER ANOTHER">
        <Tiles testTag="to-none" ids={['a', 'b']}>
          {tile('First')}
          {tile('Second')}
        </Tiles>
      </Section>
      <Section title="NAMES NOBODY HAS, ONE TWICE, ONE HIDDEN, ONE NO ROW NAMES">
        <Tiles
          testTag="to-names"
          ids={['a', 'b', 'c', 'd']}
          layouts={[{ rows: [{ cells: [{ tiles: ['x'] }, { tiles: ['a', 'a'] }, { tiles: ['c', 'b'] }] }] }]}
        >
          {tile('A: alone in its cell')}
          {tile('B: under one that is hidden')}
          <Card visible={false}>
            <Text>Hidden</Text>
          </Card>
          {tile('D: never seen')}
        </Tiles>
      </Section>
      <Section title="WIDTHS THAT ASK FOR TOO MUCH, IN 300">
        <Tiles
          testTag="to-tight"
          width={300}
          ids={['a', 'b', 'c']}
          layouts={[
            { rows: [{ cells: [{ width: 200, tiles: ['a'] }, { width: 200, tiles: ['b'] }, { tiles: ['c'] }] }] },
          ]}
        >
          {tile('200')}
          {tile('200')}
          {tile('The rest')}
        </Tiles>
      </Section>
      <Section title="64 OF THEM">
        <Tiles
          testTag="to-many"
          gap={6}
          ids={Array.from({ length: 64 }, (_, i) => `t${i}`)}
          layouts={[{ rows: [{ each: Array.from({ length: 64 }, (_, i) => `t${i}`), min: 72 }] }]}
        >
          <For each={Array.from({ length: 64 }, (_, i) => i + 1)}>{(i) => tile(String(i))}</For>
        </Tiles>
      </Section>
    </Sheet>
  )
}

// ── Spine ───────────────────────────────────────────────────────────────────

export function SpinePage() {
  const [last, setLast] = createSignal('none')
  const [gone, setGone] = createSignal(false)
  const card = (text: string, more: JSX.Element = null) => (
    <Card>
      <Text>{text}</Text>
      {more}
    </Card>
  )
  return (
    <Sheet title="Spine" tag="sq" last={last()}>
      <Section title="EVERY MARK">
        <Acts tag="sq" acts={[['less', 'One less', () => setGone((v) => !v)]]} />
        <Spine
          testTag="sq-marks"
          items={[
            { mark: 'done', label: 'Dec 1', detail: 'done' },
            { mark: 'now', label: 'Today', detail: 'Tuesday' },
            { mark: 'ask', label: 'For you', detail: '1 of 4', tone: 'attention' },
            ...(gone() ? [] : [{ mark: 'due' as const, label: 'Dec 20', detail: '5 days' }]),
            { mark: 'dot', label: 'Dec 28', detail: '13 days' },
            { label: 'Jan 5', tone: 'muted' as const },
          ]}
        >
          {card('Retry policy')}
          <Text role="small">7 working</Text>
          {card(
            'How long should both keys work?',
            <Acts
              tag="sq-answer"
              acts={[
                ['7', '7 days', () => setLast('7 days')],
                ['30', '30 days', () => setLast('30 days')],
              ]}
            />,
          )}
          {!gone() && card('Signed payloads')}
          {card('Index', <Text tone="muted">{LONG}</Text>)}
          <Text>A line of text is a row too</Text>
        </Spine>
      </Section>
      <Section title="WORDS THAT ARE TOO LONG, NONE, AND MORE CHILDREN THAN ITEMS">
        <Spine testTag="sq-long" items={[{ label: 'Wednesday the 23rd', detail: 'in eight days from now' }, {}]}>
          {card('Cut at the column')}
          {card('No words: its mark is the one of a day')}
          {card('No item: a dot')}
        </Spine>
      </Section>
      <Section title="A COLUMN OF 110, 24 APART">
        <Spine
          testTag="sq-wide"
          labelWidth={110}
          gap={24}
          items={[{ label: 'Wednesday 23', detail: 'in eight days' }, { label: 'Monday 28' }]}
        >
          {card('First')}
          {card('Second')}
        </Spine>
      </Section>
    </Sheet>
  )
}

// ── Lanes ───────────────────────────────────────────────────────────────────

export function LanesPage() {
  const [folded, setFolded] = createSignal([false, true, false, true, true])
  const [lane, setLane] = createSignal(0)
  const titles = ['To do', 'In progress', LONG, 'Done', 'Not now']
  return (
    <Page title="Lanes" subtitle={`lane ${lane()}`}>
      <Lanes
        testTag="ln-lanes"
        weight={1}
        titles={titles}
        counts={['1', '128', '0', '9,999']}
        marks={[
          { state: 'todo', hue: 'blue' },
          { state: 'doing', hue: 'blue' },
          null,
          { icon: 'circle-check', tone: 'success' },
          { icon: 'archive' },
        ]}
        folded={folded()}
        laneWidth={260}
        selected={lane()}
        onSelect={(i) => {
          setLane(i)
          setFolded((all) => all.map((v, at) => (at === i ? !v : v)))
        }}
      >
        <For each={titles}>
          {(title) => (
            <Card>
              <Text>{title}</Text>
            </Card>
          )}
        </For>
      </Lanes>
    </Page>
  )
}

// ── In a List ───────────────────────────────────────────────────────────────

/** Forty rows, each with a Ring, a Blocks, a Road, a Meter and a Pin bound to its item. */
export function FeedPage() {
  const now = useNow()
  const rows = createList({
    key: 'id',
    items: Array.from({ length: 40 }, (_, i) => {
      const p = PROJECTS[i % PROJECTS.length]
      const m = p.milestones[i % Math.max(1, p.milestones.length)]
      return {
        id: i,
        title: m?.name ?? p.name,
        subtitle: p.name,
        hue: p.hue,
        n: i + 1,
        parts: partsOf(m ?? p),
        values: partsOf(m ?? p).map((q) => q.value),
        states: partsOf(m ?? p).map((q) => q.state),
        hues: Array<Hue>(4).fill(p.hue),
        blocks: m ? blocksOf(m).slice(0, 12) : [],
        from: dayOf(now, m?.from ?? -20),
        due: m ? dayOf(now, m.due) : null,
        lands: m ? dayOf(now, m.lands) : null,
      }
    }),
  })
  return (
    <Page title="Pieces in a List">
      <List
        testTag="fd-list"
        weight={1}
        source={rows}
        templates={[
          (row) => (
            <Column gap={8} padding={[10, 16]}>
              <ListRow
                title={row.title}
                subtitle={row.subtitle}
                leading={<Ring testTag="fd-ring" label={row.title} size={36} parts={row.parts} hue={row.hue} />}
                trailing={<Pin testTag="fd-pin" n={row.n} hue={row.hue} size={20} />}
                onPress={(it) => rows.update(it.id, { parts: parts(1), blocks: [{}], lands: it.due })}
              />
              <Blocks testTag="fd-blocks" label={row.title} hue={row.hue} items={row.blocks} />
              <Road testTag="fd-road" label={row.title} hue={row.hue} from={row.from} due={row.due} lands={row.lands} />
              <Meter testTag="fd-meter" thickness={4} values={row.values} states={row.states} hues={row.hues} />
            </Column>
          ),
        ]}
      />
    </Page>
  )
}

/** As much as a Timeline takes, and more: 70 tracks, 14 things at once, 450 spans. */
export function ManyPage() {
  const now = useNow()
  const tracks = Array.from(
    { length: 70 },
    (_, t): TimelineSpanTrack => ({
      id: `t${t}`,
      label: `Project ${t + 1}`,
      hue: HUES[t % HUES.length],
      end: `${t}%`,
      parts: parts(t, 2, 5, 70 - t),
      spans: Array.from({ length: t ? 6 : 14 }, (_, i) => ({
        id: `s${i}`,
        from: dayOf(now, t ? -30 + i * 14 : -20 + i),
        to: dayOf(now, t ? -18 + i * 14 : 20 + i),
        parts: parts(6 - i, 1, 1, i),
        label: `Part ${i + 1}`,
      })),
    }),
  )
  return (
    <Page title="As much as it takes">
      <Timeline
        testTag="mn-time"
        weight={1}
        from={dayOf(now, -39)}
        to={dayOf(now, 54)}
        zone="Etc/UTC"
        now
        months
        tracks={tracks}
      />
    </Page>
  )
}
