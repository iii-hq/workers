/** The pages of what the person does: snap, words, a patch, marked rows, bars ahead, a clock, details, hold, keys, the Chat, the microphone. */
import {
  Button,
  Card,
  Chart,
  Chip,
  CodeView,
  Column,
  createList,
  createMemo,
  createSignal,
  DataGrid,
  Diff,
  defineWidget,
  type GridColumn,
  type HoldPhase,
  IconButton,
  type IiiError,
  Image,
  iii,
  type JsonValue,
  List,
  ListDetail,
  ListRow,
  Meter,
  type MicEnded,
  type MicRecording,
  Page,
  Row,
  regionAround,
  Scroll,
  Sheet as SheetOver,
  Show,
  Steps,
  Text,
  TextField,
  Timeline,
  type TimelineTrack,
  Timestamp,
  type Tone,
  type ValueHint,
  ValueView,
  Waveform,
  Widget,
} from '@iii-dev/native-ui'
import {
  CONFIRM,
  file,
  LETTER_COLUMNS,
  letters,
  MEMORIES,
  PHONE,
  PICTURES,
  TALK,
  TALK_AHEAD,
  TEMPLATE_HUES,
} from './acme'
import { Section, Sheet, useNow } from './shared'
import { DELIVERY_SMALL } from './stills'

// ── Scroll with snap ────────────────────────────────────────────────────────

export function SnapPage() {
  const [last, setLast] = createSignal('none')
  const [at, setAt] = createSignal(1)
  const pick = (name: string) => (i: number) => setLast(`${name} ${i}`)
  return (
    <Sheet title="Scroll with snap" tag="sp" last={last()}>
      <Section title="IN THE MIDDLE, WITH AT">
        <Scroll
          testTag="sp-center"
          axis="horizontal"
          snap="center"
          gap={12}
          at={at()}
          onSelect={(i) => {
            setAt(i)
            setLast(`center ${i}`)
          }}
        >
          {PICTURES.map((p, i) => (
            <Image
              testTag={`sp-picture-${i}`}
              file={file(p.path)}
              aspect={PHONE}
              height={280}
              radius={10}
              a11yLabel={p.label}
            />
          ))}
        </Scroll>
        <Row gap={8} justify="center">
          {PICTURES.map((_, i) => (
            <Chip testTag={`sp-at-${i}`} selected={at() === i} onPress={() => setAt(i)}>
              {`${i + 1}`}
            </Chip>
          ))}
          <Chip testTag="sp-at-past" onPress={() => setAt(99)}>
            99
          </Chip>
        </Row>
      </Section>
      <Section title="AT THE START, CARDS OF ANY WIDTH">
        <Scroll testTag="sp-start" axis="horizontal" snap="start" gap={12} padding={[0, 16]} onSelect={pick('start')}>
          {[220, 140, 300, 180, 260, 120, 240].map((width, i) => (
            <Card testTag={`sp-card-${i}`} width={width} height={90}>
              <Text role="strong">{`Card ${i}`}</Text>
              <Text tone="muted">{`${width} wide`}</Text>
            </Card>
          ))}
        </Scroll>
      </Section>
      <Section title="NOTHING TO SCROLL; ONE CHILD; NO SNAP">
        <Scroll testTag="sp-short" axis="horizontal" snap="center" gap={8} onSelect={pick('short')}>
          <Card width={80}>
            <Text>One</Text>
          </Card>
          <Card width={80}>
            <Text>Two</Text>
          </Card>
        </Scroll>
        <Scroll testTag="sp-none" axis="horizontal" gap={8}>
          {Array.from({ length: 12 }, (_, i) => (
            <Card width={90}>
              <Text>{`Free ${i}`}</Text>
            </Card>
          ))}
        </Scroll>
      </Section>
    </Sheet>
  )
}

/** Down the page: a Scroll that is the page's own, as one inside another of the same axis doesn't scroll. */
export function SnapDownPage() {
  const [last, setLast] = createSignal('none')
  return (
    <Page title="Scroll with snap, down">
      <Column padding={16}>
        <Text testTag="sd-last" role="code" tone="secondary">
          {last()}
        </Text>
      </Column>
      <Scroll
        testTag="sd-rows"
        weight={1}
        snap="start"
        gap={12}
        padding={[0, 16]}
        onSelect={(i) => setLast(`row ${i}`)}
      >
        {[180, 240, 140, 300, 160, 220, 260, 180].map((height, i) => (
          <Card testTag={`sd-row-${i}`} height={height}>
            <Text role="strong">{`Row ${i}`}</Text>
            <Text tone="muted">{`${height} tall`}</Text>
          </Card>
        ))}
      </Scroll>
    </Page>
  )
}

// ── Diff, words ─────────────────────────────────────────────────────────────

export function WordsPage() {
  return (
    <Sheet title="Diff, words">
      <Section title="MEMORIES SOMEBODY CORRECTED">
        {MEMORIES.map((m) => (
          <Diff testTag={`wd-${m.id}`} kind="words" before={m.before} after={m.after} />
        ))}
      </Section>
      <Section title="LARGE, SMALL">
        <Diff testTag="wd-large" kind="words" role="large" before={MEMORIES[0].before} after={MEMORIES[0].after} />
        <Diff testTag="wd-small" kind="words" role="small" before={MEMORIES[1].before} after={MEMORIES[1].after} />
      </Section>
      <Section title="LINES KEPT; NOTHING IN COMMON">
        <Diff
          testTag="wd-lines"
          kind="words"
          before={'Ship on Thursdays.\n\nAsk Leo first.'}
          after={'Ship on Fridays, after lunch.\n\nAsk Leo or Mira first.'}
        />
        <Diff testTag="wd-other" kind="words" before="Ana is allergic to peanuts." after="Prefers pnpm, never npm!" />
      </Section>
      <Section title="NEW, GONE, EQUAL">
        <Diff testTag="wd-new" kind="words" after="Mira likes short names." />
        <Diff testTag="wd-gone" kind="words" before="The shop closes at 18:00." />
        <Diff testTag="wd-same" kind="words" before="Same." after="Same." />
      </Section>
      <Section title="FIELDS OF AN OBJECT">
        <Diff
          testTag="wd-fields"
          kind="words"
          before={{ text: MEMORIES[2].before, uses: 3, tags: ['money'] }}
          after={{ text: MEMORIES[2].after, uses: 4, tags: ['money', 'shop'] }}
        />
      </Section>
      <Section title="RIGHT TO LEFT; LONG">
        <Diff
          testTag="wd-rtl"
          kind="words"
          before="المستودع بطيء عند الظهر."
          after="المستودع بطيء عند الظهر يوم الجمعة."
        />
        <Diff
          testTag="wd-long"
          kind="words"
          before={Array.from({ length: 160 }, (_, i) => `word${i}`).join(' ')}
          after={Array.from({ length: 160 }, (_, i) => (i % 23 === 7 ? 'another' : `word${i}`)).join(' ')}
        />
      </Section>
    </Sheet>
  )
}

// ── CodeView, numbers ───────────────────────────────────────────────────────

const PATCH = `@@ -12,7 +12,8 @@ export function total(lines: Line[]) {
   let sum = 0
   const seen = new Set<string>()
   for (const line of lines) {
-    if (line.coupon) sum -= line.coupon.value
+    if (line.coupon && !seen.has(line.coupon.id)) sum -= line.coupon.value
+    if (line.coupon) seen.add(line.coupon.id)
     sum += line.price * line.count
   }
   return sum
@@ -1038,5 +1039,5 @@ export function receipt(order: Order) {
   const rows = order.lines.map(row)
   rows.push(line('Coupon', order.coupon))
-  rows.push(line('Total', order.total))
+  rows.push(line('Total', total(order.lines)))
   return rows.join('\\n')
 }`

/** Each line's number in its own file: the old one's for what went, the new one's for the rest, none for a hunk's title. */
function ownLines(patch: string): (number | null)[] {
  let before = 0
  let after = 0
  return patch.split('\n').map((line) => {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line)
    if (hunk) {
      before = Number(hunk[1])
      after = Number(hunk[2])
      return null
    }
    if (line.startsWith('-')) return before++
    if (!line.startsWith('+')) before++
    return after++
  })
}

export function PatchPage() {
  const own = ownLines(PATCH)
  const [last, setLast] = createSignal('none')
  return (
    <Sheet title="CodeView, a patch" tag="pt" last={last()}>
      <Section title="THE FILE'S OWN LINES, THE SECOND HUNK'S TITLE MARKED">
        <CodeView
          testTag="pt-own"
          language="diff"
          lineNumbers
          numbers={own}
          highlight={[11]}
          selectable
          onSelect={(line) => setLast(`${line} shows ${own[line - 1] ?? 'nothing'}`)}
        >
          {PATCH}
        </CodeView>
      </Section>
      <Section title="WRAPPED">
        <CodeView testTag="pt-wrap" language="diff" lineNumbers numbers={own} wrap>
          {PATCH}
        </CodeView>
      </Section>
      <Section title="NUMBERS FOR THE FIRST HUNK ONLY">
        <CodeView testTag="pt-short" language="diff" lineNumbers numbers={own.slice(0, 10)}>
          {PATCH}
        </CodeView>
      </Section>
      <Section title="COUNTED, AS BEFORE">
        <CodeView testTag="pt-counted" language="diff" lineNumbers startLine={98}>
          {PATCH}
        </CodeView>
      </Section>
    </Sheet>
  )
}

// ── DataGrid, checked ───────────────────────────────────────────────────────

export function RowsPage() {
  const all = letters(useNow())
  const list = createList({ key: 'id', items: all })
  const [only, setOnly] = createSignal<string | null>(null)
  const [checked, setChecked] = createSignal<readonly (string | number)[]>(['m3', 'm4'])
  const [selected, setSelected] = createSignal<string | number | null>('m4')
  const [few, setFew] = createSignal<readonly (string | number)[]>(['m1'])
  const filter = (template: string | null) => {
    setOnly(template)
    list.set(template ? all.filter((l) => l.template === template) : all)
  }
  return (
    <Page
      title="Gave up"
      subtitle="emails"
      bottom={
        <Row gap={8} padding={[8, 16]}>
          <Button
            weight={1}
            testTag="dg-put-back"
            kind="primary"
            enabled={checked().length > 0}
            onPress={() => setChecked([])}
          >
            {`Put back ${checked().length}`}
          </Button>
        </Row>
      }
    >
      <Scroll axis="horizontal" padding={[8, 16]} gap={8}>
        <Chip testTag="dg-only-all" selected={only() === null} onPress={() => filter(null)}>
          {`All ${all.length}`}
        </Chip>
        {(Object.keys(TEMPLATE_HUES) as (keyof typeof TEMPLATE_HUES)[]).map((t) => (
          <Chip testTag={`dg-only-${t}`} hue={TEMPLATE_HUES[t]} selected={only() === t} onPress={() => filter(t)}>
            {`${t} ${all.filter((l) => l.template === t).length}`}
          </Chip>
        ))}
      </Scroll>
      <DataGrid
        testTag="dg-letters"
        weight={1}
        source={list}
        columns={LETTER_COLUMNS}
        checked={checked()}
        selected={selected()}
        onCheck={setChecked}
        onSelect={setSelected}
      />
      <Column padding={16} gap={8}>
        <Text testTag="dg-last" role="code" tone="secondary" maxLines={1}>
          {`${checked().length} marked, reading ${selected() ?? 'none'}: ${checked().join(' ')}`}
        </Text>
        <Text role="micro" tone="muted">
          THE SCRIPT KEEPS THREE AT MOST
        </Text>
        <DataGrid
          testTag="dg-few"
          height={180}
          source={list}
          columns={LETTER_COLUMNS}
          checked={few()}
          onCheck={(keys) => setFew(keys.length > 3 ? few() : keys)}
        />
      </Column>
    </Page>
  )
}

// ── Chart, ahead ────────────────────────────────────────────────────────────

const HOURS = [3, 5, 4, 8, 12, 9, 7, 10]
const PLANNED = [8, 6, 4, 2]

export function BarsPage() {
  const now = useNow()
  const [last, setLast] = createSignal('none')
  const [selected, setSelected] = createSignal<number | null>(9)
  return (
    <Sheet title="Chart, what is ahead" tag="br" last={last()}>
      <Section title="A CALL: ME ABOVE, THE AGENT BELOW, IN FIFTHS OF A SECOND">
        <Chart
          testTag="br-call"
          kind="bar"
          stack="opposed"
          series={TALK}
          ahead={TALK_AHEAD}
          live={{ at: now, every: 200 }}
          hues={['none', 'blue']}
          height={140}
        />
      </Section>
      <Section title="PLANNED, WITH LABELS; ONE PICKED">
        <Chart
          testTag="br-planned"
          kind="bar"
          series={HOURS}
          ahead={PLANNED}
          labels={Array.from({ length: 12 }, (_, i) => `${8 + i}h`)}
          axes
          selected={selected()}
          height={180}
          onSelect={(i) => {
            setSelected(i)
            setLast(`${i < HOURS.length ? 'done' : 'planned'} ${i}`)
          }}
        />
      </Section>
      <Section title="TWO SIDE BY SIDE; A BAR EACH 10 S">
        <Chart
          testTag="br-beside"
          kind="bar"
          series={[HOURS, HOURS.map((n) => n / 2)]}
          ahead={[PLANNED, PLANNED]}
          height={120}
        />
        <Chart
          testTag="br-live"
          kind="bar"
          series={HOURS}
          ahead={PLANNED}
          live={{ at: now, every: 10_000 }}
          axes
          height={140}
        />
      </Section>
      <Section title="READ, AND THERE WAS NONE; NOT READ">
        <Chart testTag="br-zeros" kind="bar" series={[4, 0, 0, 2, null, null, 0, 5]} zeros height={90} />
        <Chart testTag="br-zeros-small" kind="bar" series={[0, 420, 1, 380, 0, 2, null, 510]} zeros height={90} />
        <Chart
          testTag="br-zeros-opposed"
          kind="bar"
          stack="opposed"
          series={[
            [400, 0, 0, 2, null, 0, 1],
            [1, 300, 0, 0, null, null, 280],
          ]}
          zeros
          height={120}
        />
      </Section>
      <Section title="NOTHING DONE YET; NOTHING AHEAD; THIN BARS">
        <Chart testTag="br-only-ahead" kind="bar" series={[]} ahead={PLANNED} height={90} />
        <Chart testTag="br-no-ahead" kind="bar" series={HOURS} ahead={[]} height={90} />
        <Chart
          testTag="br-thin"
          kind="bar"
          series={Array.from({ length: 200 }, (_, i) => 3 + (i % 9))}
          ahead={Array.from({ length: 60 }, (_, i) => 3 + (i % 7))}
          height={90}
        />
      </Section>
    </Sheet>
  )
}

// ── Timestamp, size; Timeline, muted ────────────────────────────────────────

const MIN = 60_000
const HOUR = 60 * MIN

export function TimePage() {
  const now = useNow()
  const [last, setLast] = createSignal('none')
  const marks = [
    { id: 'early', at: now - 4 * HOUR, for: 20 * MIN },
    { id: 'failed', at: now - 2 * HOUR, for: 12 * MIN, state: 'failed' as const },
    { id: 'next', at: now + 2 * HOUR, for: 20 * MIN },
  ]
  const tracks: TimelineTrack[] = [
    { id: 'orders', label: 'Orders', detail: 'every 2 h', hue: 'teal', marks },
    { id: 'digest', label: 'Digest', detail: 'switched off', hue: 'teal', muted: true, marks },
    {
      id: 'sync',
      label: 'Sync',
      detail: 'silenced until 18:00',
      hue: 'blue',
      muted: true,
      band: { every: 5 * MIN },
      marks: marks.slice(1, 2),
    },
    { id: 'invoices', label: 'Invoices', detail: 'every Monday', hue: 'amber', marks: [], note: 'Next Mon 08:00' },
    { id: 'backup', label: 'Backup', detail: 'failed twice', detailTone: 'danger', hue: 'purple', marks },
  ]
  return (
    <Sheet title="A clock, and a muted track" tag="tm" last={last()}>
      <Section title="COUNTING UP, 72 DP">
        <Timestamp testTag="tm-clock" at={now - 754_000} style="elapsed" size={72} />
      </Section>
      <Section title="PAST AN HOUR, 120 DP, IN 160 DP OF WIDTH">
        <Timestamp testTag="tm-fits" at={now - 3_753_000} style="elapsed" size={120} width={160} tone="danger" />
      </Section>
      <Section title="4 DP IS 16; NO SIZE; A TIME OF DAY IGNORES IT">
        <Row gap={16} align="center">
          <Timestamp testTag="tm-least" at={now - 754_000} style="elapsed" size={4} />
          <Timestamp testTag="tm-role" at={now - 754_000} style="elapsed" role="code" />
          <Timestamp testTag="tm-time" at={now} style="time" size={72} />
        </Row>
      </Section>
      <Section title="THE SAME MARKS, THE SECOND SWITCHED OFF">
        <Timeline
          testTag="tm-lanes"
          from={now - 6 * HOUR}
          to={now + 6 * HOUR}
          now
          tracks={tracks}
          onSelect={(track, mark) => setLast(`${track} ${mark ?? 'off its marks'}`)}
        />
      </Section>
      <Section title="NOW WHERE THE NOTE WOULD BE">
        <Timeline
          testTag="tm-note"
          from={now - 11 * HOUR}
          to={now + HOUR}
          now
          nowLabel="Today"
          tracks={tracks.slice(3)}
        />
      </Section>
    </Sheet>
  )
}

// ── Details: a figure, a title, a name, tones, an end ───────────────────────

const LONG = 'Count a coupon once, even when the order is split in two and each half ships on its own day'

interface Delivery {
  id: string
  to: string
  tries: number
}
const DELIVERIES: Delivery[] = [
  { id: 'o4812', to: 'lia@moreira.example', tries: 1 },
  { id: 'o4813', to: 'rui@tavares.example', tries: 5 },
  { id: 'o4814', to: 'davi@rocha.example', tries: 3 },
]
/** At most `limit` tries: from there on the cell is in the danger tone, and says so. */
const triesUpTo = (limit: number): GridColumn<Delivery>[] => [
  { id: 'to', title: 'to', width: 200 },
  {
    id: 'tries',
    title: 'tries',
    value: (d) => (d.tries >= limit ? `${d.tries}, gave up` : `${d.tries}`),
    tone: (d) => (d.tries >= limit ? 'danger' : null),
  },
]

const PAID: readonly ValueHint[] = [{ path: ['paid'], tone: 'danger', note: '8.50 short' }]

export function DetailsPage() {
  const now = useNow()
  const deliveries = createList<Delivery>({ key: 'id', items: DELIVERIES })
  const [limit, setLimit] = createSignal(5)
  const [name, setName] = createSignal('Friday’s fix')
  const [value, setValue] = createSignal<JsonValue>({ total: 128.5, paid: 120, note: 'one coupon counted twice' })
  return (
    <Sheet title="Details" tag="dt" last={`${limit()} tries, ${name() || 'no name'}`}>
      <Section title="A FIGURE OF 72; OF 40, WRAPPED; OF 4, WHICH IS 16">
        <Text testTag="dt-figure" size={72} role="strong">
          1,204
        </Text>
        <Text testTag="dt-wrapped" size={40} maxLines={2}>
          Forty-one e-mails gave up between one and two in the afternoon
        </Text>
        <Text testTag="dt-least" size={4}>
          Sixteen
        </Text>
      </Section>
      <Section title="A TITLE OF ONE LINE, TWO, THREE">
        {[1, 2, 3].map((lines) => (
          <ListRow
            testTag={`dt-title-${lines}`}
            title={LONG}
            titleLines={lines}
            subtitle="acme/shop"
            time={now - 4 * MIN}
            hue="teal"
            chevron
          />
        ))}
      </Section>
      <Section title="A NAME, WITH NO BOX; WITH AN ERROR">
        <TextField testTag="dt-name" role="title" placeholder="A name for it" value={name()} onChange={setName} />
        <TextField testTag="dt-name-error" role="large" label="Its name" placeholder="A name" error="It needs one" />
      </Section>
      <Section title="A VALUE IN A TONE, READ AND EDITED">
        <ValueView testTag="dt-value" value={value()} hints={PAID} />
        <ValueView
          testTag="dt-value-edited"
          value={value()}
          hints={PAID}
          editable
          onEdit={(path, next) => setValue((v) => ({ ...(v as object), [String(path[0])]: next }))}
        />
      </Section>
      <Section title="CELLS IN A TONE">
        <DataGrid testTag="dt-grid" height={180} source={deliveries} columns={triesUpTo(limit())} />
        <Row gap={8}>
          {[5, 3].map((n) => (
            <Chip testTag={`dt-limit-${n}`} selected={limit() === n} onPress={() => setLimit(n)}>
              {`${n} tries`}
            </Chip>
          ))}
        </Row>
      </Section>
      <Section title="PARTS IN A TONE, THE OTHERS IN THEIR HUE">
        <Meter
          testTag="dt-meter"
          values={[31, 7, 3]}
          hues={['green', 'blue', 'purple']}
          tones={['default', null, 'danger']}
          labels={['delivered', 'on their way', 'gave up']}
        />
      </Section>
      <Section title="STEPS THAT ENDED AT">
        <Steps
          testTag="dt-steps"
          items={[
            { title: 'Paid', detail: 'By card', state: 'done', end: '13:58' },
            { title: LONG, state: 'done', end: '14:22' },
            { title: 'Out for delivery', state: 'active' },
          ]}
        />
      </Section>
    </Sheet>
  )
}

// ── Hold ────────────────────────────────────────────────────────────────────

const HELD: Record<HoldPhase, string> = {
  start: 'Listening. Let go to send, slide away to cancel.',
  out: 'Let go to cancel.',
  back: 'Listening. Let go to send, slide away to cancel.',
  release: 'Sent.',
  cancel: 'Canceled.',
}

export function HoldPage() {
  const [last, setLast] = createSignal('none')
  const [says, setSays] = createSignal('Hold to talk.')
  return (
    <Sheet title="Hold" tag="hd" last={last()}>
      <Column gap={12} align="center" padding={[40, 0]}>
        <IconButton
          testTag="hd-mic"
          icon="mic"
          label="Talk"
          size={64}
          onPress={() => setLast('mic pressed')}
          onHold={(phase) => {
            setLast(`mic ${phase}`)
            setSays(HELD[phase])
          }}
        />
        <Text testTag="hd-says" tone="secondary">
          {says()}
        </Text>
      </Column>
      <Section title="PRESS, LONG PRESS AND HOLD; HOLD ALONE">
        <Button
          testTag="hd-all"
          icon="hand"
          onPress={() => setLast('all pressed')}
          onLongPress={() => setLast('all long')}
          onHold={(phase) => setLast(`all ${phase}`)}
        >
          All three
        </Button>
        <Button testTag="hd-only" kind="primary" onHold={(phase) => setLast(`only ${phase}`)}>
          Only hold
        </Button>
      </Section>
      <Section title="OFF; LOADING">
        <Button testTag="hd-off" enabled={false} onHold={(phase) => setLast(`off ${phase}`)}>
          Off
        </Button>
        <Button testTag="hd-loading" loading onHold={(phase) => setLast(`loading ${phase}`)}>
          Loading
        </Button>
      </Section>
    </Sheet>
  )
}

// ── Shortcuts ───────────────────────────────────────────────────────────────

/** Why a pull request waits, in its tone; the longest is cut at its end, the path in its middle. */
const REASONS: { says: string; tone?: Tone; mono?: boolean }[] = [
  { says: 'Mira approved, 1 check failed', tone: 'danger' },
  {
    says: 'Asked for your review 2 h ago, after Client said that the total on the receipt was wrong',
    tone: 'attention',
  },
  { says: 'packages/checkout/src/receipts/totals/count-a-coupon-once.test.ts', mono: true },
  { says: 'Ready to merge', tone: 'success' },
  { says: 'Draft' },
]

export function KeysPage() {
  const [last, setLast] = createSignal('none')
  const [at, setAt] = createSignal(0)
  const [open, setOpen] = createSignal(false)
  const [sheet, setSheet] = createSignal(false)
  const [text, setText] = createSignal('')
  const move = (by: number) => setAt((i) => Math.max(0, Math.min(7, i + by)))
  const list = (id: string) => {
    setLast(`list ${id}`)
    if (id === 'next') move(1)
    if (id === 'previous') move(-1)
    if (id === 'open') setOpen(true)
  }
  return (
    <Page
      title="Keys"
      shortcuts={[
        { id: 'next', keys: 'j', label: 'Next one' },
        { id: 'previous', keys: 'k', label: 'The one before' },
        { id: 'open', keys: 'enter', label: 'Open it' },
        { id: 'done', keys: 'mod+enter', label: 'Mark as done' },
        { id: 'all', keys: 'shift+a', label: 'Pick all' },
        { id: 'both', keys: 'shift+mod+arrowdown', label: 'To the last' },
        { id: 'help', keys: '/', label: 'Find' },
        { id: 'wrong', keys: 'ctrl+meta+z', label: 'Never: not keys of the catalogue' },
      ]}
      onShortcut={list}
    >
      <ListDetail
        weight={1}
        listTitle="Keys"
        showDetail={open()}
        onDismiss={() => setOpen(false)}
        list={
          <Scroll weight={1}>
            <Column>
              <Column padding={16} gap={12}>
                <Text testTag="ky-last" role="code" tone="secondary">
                  {last()}
                </Text>
                <TextField testTag="ky-field" label="A field keeps the letters" value={text()} onChange={setText} />
                <Button testTag="ky-sheet" small onPress={() => setSheet(true)}>
                  A sheet over it
                </Button>
              </Column>
              {Array.from({ length: 8 }, (_, i) => (
                <ListRow
                  testTag={`ky-row-${i}`}
                  title={`Pull request #${482 - i}`}
                  subtitle={REASONS[i % REASONS.length].says}
                  subtitleTone={REASONS[i % REASONS.length].tone ?? 'default'}
                  subtitleMono={REASONS[i % REASONS.length].mono ?? false}
                  selected={at() === i}
                  onPress={() => {
                    setAt(i)
                    setOpen(true)
                  }}
                />
              ))}
            </Column>
          </Scroll>
        }
        detail={
          <Page
            title={`#${482 - at()}`}
            shortcuts={[
              { id: 'approve', keys: 'a', label: 'Approve' },
              { id: 'next', keys: 'j', label: 'Next change' },
              { id: 'back', keys: 'mod+arrowleft', label: 'Back to the list' },
            ]}
            onShortcut={(id) => {
              setLast(`detail ${id}`)
              if (id === 'back') setOpen(false)
            }}
          >
            <Column padding={16} gap={12}>
              <Text testTag="ky-detail">{`The detail has a, j and mod+arrowleft. Last: ${last()}`}</Text>
              <Row gap={8}>
                <Button testTag="ky-approve" kind="primary" keys="a" onPress={() => setLast('pressed approve')}>
                  Approve
                </Button>
                <Button testTag="ky-back" keys="mod+arrowleft" onPress={() => setOpen(false)}>
                  Back to the list
                </Button>
              </Row>
            </Column>
          </Page>
        }
      />
      <SheetOver open={sheet()} title="Over the page" onDismiss={() => setSheet(false)}>
        <Column padding={16}>
          <Text>The keys of the page wait.</Text>
        </Column>
      </SheetOver>
    </Page>
  )
}

// ── The Chat ────────────────────────────────────────────────────────────────

export function ChatPage() {
  const [last, setLast] = createSignal('none')
  const say = (what: string, asked: Promise<boolean>) =>
    void asked.then(
      (opened) => setLast(`${what}: ${opened ? 'opened' : 'not opened'}`),
      (err: IiiError) => setLast(`${what}: ${err.code}`),
    )
  const ask = 'Look at acme/shop #482: why does the end to end check fail on the phone?'
  return (
    <Sheet title="The Chat" tag="ch" last={last()}>
      <Button testTag="ch-start" kind="primary" icon="message-square" onPress={() => say('start', iii.chat.start(ask))}>
        Ask an agent about it
      </Button>
      <Button testTag="ch-open" onPress={() => say('open', iii.chat.open('demo-session'))}>
        Open the conversation that made it
      </Button>
      <Button testTag="ch-gone" onPress={() => say('gone', iii.chat.open('no-such-session'))}>
        Open one that is gone
      </Button>
      <Button testTag="ch-empty" onPress={() => say('empty', iii.chat.start('  '))}>
        Start with nothing to say
      </Button>
    </Sheet>
  )
}

// ── The microphone ──────────────────────────────────────────────────────────

let sessions = 0
/** Where a recording goes: `session` tells one from another in the worker. */
const soundOf = (session: string) => ({
  fn: 'catalog6::sound',
  args: { session, seq: '$seq', pcm16: '$pcm', last: '$last' },
})

export function MicPage() {
  const [last, setLast] = createSignal('none')
  const [recording, setRecording] = createSignal<MicRecording | null>(null)
  const ended = ({ reason, seconds, message }: MicEnded) => {
    setLast(`${reason} after ${seconds.toFixed(1)} s${message ? `: ${message}` : ''}`)
    setRecording(null)
  }
  async function record(options: { seconds?: number; later?: boolean } = {}) {
    const to = soundOf(`s${++sessions}`)
    try {
      const started = await iii.mic.start({ seconds: options.seconds, ...(options.later ? {} : { to }) })
      setRecording(started)
      setLast('recording')
      void started.done.then(ended)
      if (options.later) setTimeout(() => void started.sendTo(to).catch((err: IiiError) => setLast(err.code)), 1500)
      return started
    } catch (err) {
      setLast((err as IiiError).code)
      return null
    }
  }
  /** A finger can let go before the system said yes. */
  let holding: Promise<MicRecording | null> | null = null
  const hold = (phase: HoldPhase) => {
    if (phase === 'start') holding = record()
    if (phase === 'release' || phase === 'cancel') void holding?.then((r) => r?.stop())
  }
  return (
    <Sheet title="The microphone" tag="mc" last={last()}>
      <Card>
        <Waveform testTag="mc-wave" source="mic" height={56} />
        <Row gap={8} align="center" justify="center">
          <IconButton testTag="mc-hold" icon="mic" label="Hold to talk" size={56} onHold={hold} />
        </Row>
      </Card>
      <Row gap={8} wrap>
        <Button testTag="mc-start" kind="primary" onPress={() => void record()}>
          Record
        </Button>
        <Button testTag="mc-short" onPress={() => void record({ seconds: 3 })}>
          3 s at most
        </Button>
        <Button testTag="mc-later" onPress={() => void record({ later: true })}>
          Say where after 1.5 s
        </Button>
        <Button
          testTag="mc-stop"
          kind="outline"
          enabled={recording() !== null}
          onPress={() => void recording()?.stop()}
        >
          Stop
        </Button>
      </Row>
      <Section title="IN ANOTHER COLOUR">
        <Waveform testTag="mc-wave-hue" source="mic" hue="rose" height={40} />
      </Section>
    </Sheet>
  )
}

// ── A List template ─────────────────────────────────────────────────────────

export function FeedPage() {
  const now = useNow()
  const [last, setLast] = createSignal('none')
  const items = createList({
    key: 'id',
    items: Array.from({ length: 30 }, (_, i) => ({
      id: `f${i}`,
      title: i % 3 ? 'Clicked “Confirm receipt”' : 'Clicked the field under “Counted”',
      detail: i % 3 ? 'The total went from 11 to 12' : 'Nothing changed in 4 s, so it pressed again',
      tone: (i % 3 ? 'default' : 'warning') as Tone,
      time: now - i * 47_000,
      file: file(i % 2 ? 'delivery-done.jpg' : 'delivery.jpg', `delivery-${i % 2}`),
      region: i % 3 ? regionAround(CONFIRM.x, CONFIRM.y, 0.2, 0.18) : regionAround(0.582, 0.372, 0.2, 0.18),
      point: i % 3 ? CONFIRM : { x: 0.582, y: 0.372 },
      before: MEMORIES[i % 3].before,
      after: MEMORIES[i % 3].after,
    })),
  })
  return (
    <Page title="Pieces in a List">
      <Column padding={16}>
        <Text testTag="fd-last" role="code" tone="secondary">
          {last()}
        </Text>
      </Column>
      <List
        testTag="fd-list"
        weight={1}
        source={items}
        templates={[
          (row) => (
            <Card gap={8}>
              <ListRow
                time={row.time}
                title={row.title}
                subtitle={row.detail}
                subtitleTone={row.tone}
                onPress={(item: { id: string }) => setLast(`row ${item.id}`)}
              />
              <Image
                testTag="fd-picture"
                file={row.file}
                region={row.region}
                point={row.point}
                height={110}
                width={-1}
                zoom
              />
              <Diff testTag="fd-words" kind="words" before={row.before} after={row.after} />
            </Card>
          ),
        ]}
      />
    </Page>
  )
}

// ── A widget ────────────────────────────────────────────────────────────────

export const lastClick = defineWidget({
  title: 'Last click',
  icon: 'mouse-pointer-click',
  blurb: 'Where the agent clicked last, and a way to answer it',
  sizes: ['M', 'L'],
  view: () => {
    const [last, setLast] = createSignal('Receives delivery 4418')
    const talking = createMemo(() => last() === 'Listening')
    const talk = () =>
      void iii.mic.start({ to: soundOf('widget'), seconds: 10 }).then(
        (r) => {
          setLast('Listening')
          void r.done.then((d) => setLast(`Heard ${d.seconds.toFixed(1)} s`))
        },
        (err: IiiError) => setLast(err.code),
      )
    return (
      <Widget title="Sandbox">
        <Column gap={8} height={-1}>
          <Image
            testTag="wg-picture"
            weight={1}
            width={-1}
            src={DELIVERY_SMALL}
            file={file('delivery.jpg', 'delivery-1')}
            region={regionAround(CONFIRM.x, CONFIRM.y, 0.4, 0.3)}
            point={CONFIRM}
          />
          <Show when={talking()}>
            <Waveform source="mic" height={20} />
          </Show>
          <Row gap={8} align="center">
            <Text testTag="wg-last" weight={1} role="small" tone="secondary" maxLines={1}>
              {last()}
            </Text>
            <IconButton testTag="wg-talk" icon="mic" label="Talk" onPress={talk} />
            <Button testTag="wg-open" small onPress={() => void iii.nav.push('zoom', { path: 'delivery.jpg' })}>
              Open
            </Button>
          </Row>
        </Column>
      </Widget>
    )
  },
})
