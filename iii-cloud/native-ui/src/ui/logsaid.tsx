/** The log said once: every sentence with how often, since when, and when it was said. */

import {
  type Accessor,
  type Bound,
  Box,
  Button,
  Chart,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  Sentence as Gaps,
  type Hue,
  IconButton,
  type IconName,
  iii,
  type JSX,
  List,
  ListRow,
  onCleanup,
  Row,
  Show,
  Spinner,
  StatusPanel,
  Text,
  Timestamp,
  type Tone,
  untrack,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import type { Level } from '../model/api'
import {
  ALL,
  atLeast,
  type Capped,
  clean,
  drawnText,
  goneText,
  type Hole,
  headline,
  isFar,
  isNarrow,
  manyOf,
  newsLine,
  oneLine,
  partText,
  type SaidLine,
  type SaidLog,
  type Section,
  type Sentence,
  saidText,
  sayParts,
  sayText,
  seconds,
  sections,
  sinceLive,
  thenAndNow,
  varied,
  whyUnknown,
  wrong,
} from '../model/logs'
import { isLive, linesOf } from '../model/logs-read'
import { fraction, versionBefore } from '../model/versions'
import { grouped, LEVEL, lasting, many, SECOND, why } from '../model/words'
import { now, toast } from '../store'
import { AtMoment, Over } from './clock'
import { HandButton } from './hand'
import { Narrowed } from './loghead'
import { againLog, isGone, type LogPlace, numbered, problemFrom, worst } from './logplace'
import { BackButton } from './need'
import { atOrOn, Dated, Heading, hourOf, low, room, StateMark, TONE, Unhidden } from './parts'
import { Release } from './release'
import { Refused } from './until'

// ── The rows ────────────────────────────────────────────────────────────────

/** Rows made in one step. */
const ROWS = 60
/** The width of the small charts, and of the version over them. */
const CHART = 96

interface SaidRow {
  key: string
  kind: 0 | 1
  title: string
  aside: string
  who: string
  hue: Hue
  tone: Tone
  /** The time under its bars, and what it is. */
  word: string
  at: number | null
  style: 'time' | 'dateTime'
  series: (number | null)[][]
  tones: (Tone | null)[]
  hues: Hue[]
  max: number
  /** Where not all was read, none is drawn: nothing there is not none. */
  zeros: boolean
  selected: boolean
}

const BLANK: Omit<SaidRow, 'key' | 'title' | 'kind'> = {
  aside: '',
  who: '',
  hue: 'none',
  tone: 'default',
  word: '',
  at: null,
  style: 'time',
  series: [[]],
  tones: [null],
  hues: ['blue'],
  max: 1,
  zeros: false,
  selected: false,
}

function rowOf(p: LogPlace, s: Sentence, open: string | null): SaidRow {
  const gone = s.state === 'gone'
  const at = gone ? s.last : s.first
  const hue = p.hueOf(s.who)
  const bars = gone ? s.beforeBuckets : s.buckets
  return {
    ...BLANK,
    key: s.id,
    kind: 1,
    title: drawnText(s),
    who: [
      s.who,
      wrong(s.level) ? LEVEL[s.level] : null,
      gone
        ? goneText(s)
        : `${saidText(p.said().value, s)}${s.state === 'same' && s.before !== null && room() === 'desk' ? `, ${grouped(s.before)} before` : ''}`,
    ]
      .filter((x) => x)
      .join(' · '),
    hue,
    tone: s.state === 'new' || wrong(s.level) ? 'default' : 'secondary',
    word: gone ? 'last' : 'from',
    at,
    style: at !== null && isFar(at, now()) ? 'dateTime' : 'time',
    series: [[...bars]],
    tones: [wrong(s.level) ? TONE[s.level] : null],
    hues: [hue === 'none' ? 'blue' : hue],
    max: Math.max(1, ...bars.map((n) => n ?? 0)),
    zeros: bars.includes(null),
    selected: s.id === open,
  }
}

/** Sentences under their headings; what is written over them scrolls with them. */
export function SaidList(props: {
  place: LogPlace
  sections: Accessor<readonly Section[]>
  header?: JSX.Element
  footer?: JSX.Element
  testTag?: string
}) {
  const p = () => props.place
  const rows = createList<SaidRow>({ key: 'key', kind: 'kind' })
  // Four hundred rows in one step would hold the screen: the first ones at once, the others right after.
  createEffect(() => {
    p().names()
    const open = p().open()
    const all = props.sections().flatMap((x, i): (() => SaidRow)[] => [
      () => ({
        ...BLANK,
        key: `head ${x.id} ${i}`,
        kind: 0 as const,
        title: x.title,
        aside: grouped(x.sentences.length),
      }),
      ...x.sentences.map((s) => () => rowOf(p(), s, open)),
    ])
    let soon: ReturnType<typeof setTimeout> | undefined
    const had = untrack(() => rows.items().length)
    const made: SaidRow[] = []
    const more = () => {
      for (const make of all.slice(made.length, made.length + ROWS)) made.push(make())
      const rest = made.length < all.length
      // What was there stays until its turn comes, so nothing moves under the finger.
      if (!rest || made.length >= had) rows.set([...made])
      if (rest) soon = setTimeout(more, 0)
    }
    untrack(more)
    onCleanup(() => clearTimeout(soon))
  })
  const line = () => liveAt(p())
  // The app turns its circle until it is told that this is over: at the answer, whichever, or once none can come.
  const [pulled, setPulled] = createSignal(false)
  createEffect(() => {
    const { at, error } = p().said()
    if (at || error) setPulled(false)
  })
  createEffect(() => {
    if (!pulled()) return
    const end = setTimeout(() => setPulled(false), iii.env.online ? 30 * SECOND : SECOND)
    onCleanup(() => clearTimeout(end))
  })
  return (
    <List
      testTag={props.testTag ?? 'said'}
      weight={1}
      source={rows}
      refreshing={pulled()}
      onRefresh={() => {
        setPulled(true)
        againLog(p().env())
      }}
      header={props.header}
      footer={props.footer}
      templates={[
        (row: Bound<SaidRow>) => (
          <Row gap={12} align="center" padding={[18, 16, 6, 16]}>
            <Text role="micro" tone="muted" maxLines={1} text={row.title} />
            <Text role="micro" tone="faint" weight={1} align="end" text={row.aside} />
          </Row>
        ),
        (row: Bound<SaidRow>) => (
          <ListRow
            title={row.title}
            titleLines={3}
            subtitle={row.who}
            tone={row.tone}
            hue={row.hue}
            selected={row.selected}
            onPress={(item: SaidRow) => p().setOpen(item.key)}
            onLongPress={(item: SaidRow) => void menu(p(), item.key)}
            trailing={
              <Column width={CHART} gap={2} align="end">
                <Box width={CHART} height={28}>
                  <AtMoment at={line()} span={LINE}>
                    <Divider vertical height={28} />
                  </AtMoment>
                  <Chart
                    kind="bar"
                    width={CHART}
                    height={28}
                    series={row.series}
                    tones={row.tones}
                    hues={row.hues}
                    max={row.max}
                    zeros={row.zeros}
                    a11yLabel={row.title}
                  />
                </Box>
                <Row gap={4} align="center">
                  <Text role="codeSmall" tone="faint" text={row.word} />
                  <Timestamp at={row.at} style={row.style} role="codeSmall" tone="muted" />
                </Row>
              </Column>
            }
          />
        ),
      ]}
    />
  )
}

const LINE = { from: 0, to: 1 }
/** Where the version went live along the time told, 0 to 1; null: outside of it. */
function liveAt(p: LogPlace): number | null {
  const log = p.said().value
  const live = log?.compared?.live
  if (!log || !live || live <= log.from || live >= log.to) return null
  return fraction(live, log.from, log.to)
}

/** What a held sentence offers. */
async function menu(p: LogPlace, id: string): Promise<void> {
  const s = p.said().value?.sentences.find((x) => x.id === id)
  if (!s) return
  const i = await iii.ui.actionMenu(null, {
    title: s.who,
    actions: [
      { label: 'Copy it', icon: 'copy' },
      { label: 'Quiet it', icon: 'eye-off' },
      { label: `Only ${s.who}`, icon: 'list-filter' },
    ],
  })
  if (i === 0) await copy(sayText(s))
  if (i === 1) hush(p, s)
  if (i === 2) p.ask({ worker: s.who })
}
function hush(p: LogPlace, s: Sentence): void {
  p.quiet.hush(s.id)
  if (p.open() === s.id) p.setOpen(null)
  toast('It is quiet here now')
}

// ── What stands over them ───────────────────────────────────────────────────

const MARKS = 'iii cloud marks a line by the level it starts with, or by “level” in JSON.'
/** How old it is, and in one line that it wasn't read whole: why, once somebody asks. */
export function Caveats(props: { place: LogPlace }) {
  const p = () => props.place
  const log = () => p().said().value
  const error = () => (log() ? p().said().error : null)
  const part = createMemo(() => {
    const l = log()
    return l ? partText(l) : null
  })
  const [open, setOpen] = createSignal(false)
  const whys = () => {
    const l = log()
    // What was read to its last line goes by the mark of each line: an error without one is among the others.
    const marks = l && (l.capped || l.compared?.partly) ? MARKS : null
    return [l?.compared?.partly, marks, l?.unhidden].filter((x): x is string => !!x)
  }
  return (
    <Column gap={6} visible={!!(part() || error())}>
      <Show when={error()}>
        {(e) => (
          <Dated
            testTag="old"
            words={`Couldn’t read it again: ${why(e())}. This is from`}
            at={p().said().at}
            style="relative"
            tone="warning"
          />
        )}
      </Show>
      <Show when={part()}>
        {(text) => (
          <Row>
            <Button
              testTag="in-part"
              kind="ghost"
              small
              trailingIcon={open() ? 'chevron-up' : 'chevron-down'}
              a11yLabel={`${text()}. ${open() ? 'Close' : 'Why'}`}
              onPress={() => setOpen((x) => !x)}
            >
              {text()}
            </Button>
          </Row>
        )}
      </Show>
      <Show when={part() && open()}>
        <Column gap={6} testTag="in-part-why">
          <Show when={log()?.capped}>{(c: Accessor<Capped>) => <CappedLine capped={c()} />}</Show>
          <For each={whys()}>
            {(text) => (
              <Text role="small" tone="muted">
                {text}
              </Text>
            )}
          </For>
          <Show when={log()?.rest}>
            {(r) => (
              <Text role="small" tone="muted" testTag="rest">
                {`${many(r().sentences, 'more thing')} it said, ${many(r().lines, 'line')} in all, ${r().sentences === 1 ? 'isn’t' : 'aren’t'} listed. Search, or pick a worker, to see them.`}
              </Text>
            )}
          </Show>
        </Column>
      </Show>
    </Column>
  )
}
const CappedLine = (props: { capped: Capped }) => (
  <Column gap={2} testTag="capped">
    <Row gap={4} wrap align="center" visible={props.capped.at !== null}>
      <Text role="small" tone="warning">
        Read whole back to
      </Text>
      <Timestamp
        at={props.capped.at}
        style={props.capped.at !== null && isFar(props.capped.at, now()) ? 'dateTime' : 'time'}
        role="codeSmall"
        tone="warning"
      />
    </Row>
    <Text role="small" tone="muted">
      {props.capped.message}
    </Text>
  </Column>
)

/** The version over the charts: where it stands in the time told. */
function VersionOver(props: { place: LogPlace }) {
  const c = () => props.place.said().value?.compared
  return (
    <Show when={liveAt(props.place) !== null && c()?.number}>
      <Column width={CHART} testTag="version-over">
        <Over
          marks={[
            {
              id: 'live',
              number: c()?.number ?? 0,
              at: liveAt(props.place) ?? 0,
              state: 'live',
              heard: `#${c()?.number} went live here`,
            },
          ]}
          width={CHART}
        />
      </Column>
    </Show>
  )
}

export function SaidHeader(props: { place: LogPlace; over?: boolean; children?: JSX.Element }) {
  const p = () => props.place
  const log = () => p().said().value
  const whole = () => !p().filter().problems && p().filter().worker === null
  const phone = () => room() === 'phone'
  // With nothing to list the page says so by itself, once.
  const some = () => p().shown().length > 0
  return (
    <Column gap={10} padding={phone() ? [8, 16, 0, 16] : [10, 16, 0, 16]} testTag="said-head">
      <Column gap={4} visible={some()}>
        <Text role="title" size={phone() ? 28 : 26} maxLines={3} testTag="headline">
          {log() ? headline(log() as NonNullable<ReturnType<typeof log>>, p().shown(), whole()) : ''}
        </Text>
        <Text tone="secondary" testTag="news">
          {log() ? (newsLine(log() as never, p().shown()) ?? whyUnknown(log() as never) ?? '') : ''}
        </Text>
      </Column>
      <Row gap={8} wrap visible={isNarrow({ ...p().filter(), search: phone() ? p().filter().search : '' })}>
        <Narrowed place={p()} but={phone() ? [] : ['words']} />
      </Row>
      <Caveats place={p()} />
      <Quieted place={p()} />
      {props.children}
      <Row align="end" justify="spaceBetween" visible={!!props.over && liveAt(p()) !== null}>
        <Text role="micro" tone="muted">
          {isLive(p().window()) ? `THE LAST ${(p().window() as { hours: number }).hours} HOURS` : 'THAT TIME'}
        </Text>
        <VersionOver place={p()} />
      </Row>
    </Column>
  )
}

/** The quiet ones are counted where they would stand: a silence nobody forgets. */
function Quieted(props: { place: LogPlace }) {
  const p = () => props.place
  const hidden = createMemo(() => (p().said().value?.sentences ?? []).filter((s) => p().quiet.ids().has(s.id)))
  return (
    <Show when={hidden().length}>
      <Row gap={8} align="center" testTag="quieted">
        <Text role="small" tone="muted" weight={1}>
          {`${many(hidden().length, 'thing')} you quieted, ${many(
            hidden().reduce((a, s) => a + s.count, 0),
            'line',
          )}`}
        </Text>
        <Button testTag="hear" kind="ghost" small onPress={() => p().quiet.hear()}>
          Hear again
        </Button>
      </Row>
    </Show>
  )
}

/** What a page of the log shows when there is nothing to list. */
export function SaidState(props: { place: LogPlace; children: JSX.Element }) {
  const p = () => props.place
  const log = () => p().said().value
  const failed = () => (log() ? null : p().said().error)
  return (
    <Show
      when={log()}
      fallback={
        <Show when={failed()} fallback={<Reading />}>
          <Refused
            error={failed()}
            testTag="error"
            icon="scroll-text"
            title="Couldn’t read the log"
            onAgain={() => againLog(p().env())}
          />
        </Show>
      }
    >
      {props.children}
    </Show>
  )
}
/** Up to twenty thousand lines take a while: it says so rather than turn for ever. */
function Reading() {
  const [slow, setSlow] = createSignal(false)
  const soon = setTimeout(() => setSlow(true), 2500)
  onCleanup(() => clearTimeout(soon))
  return (
    <Column gap={12} padding={32} align="center" testTag="reading">
      <Spinner />
      <Text role="small" tone="muted" visible={slow()} align="center">
        It reads every line of that time once. A few seconds more.
      </Text>
    </Column>
  )
}

export const nothingSaid = (p: LogPlace, log: SaidLog | null = null): { title: string; description: string } => {
  const f = p.filter()
  // Where not all of it was read, none was found in what was.
  if (log && !(log.whole.problems && (f.problems || log.whole.others)))
    return {
      title: `Nothing in the ${many(log.read, 'line')} that ${log.read === 1 ? 'was' : 'were'} read`,
      description: log.capped?.message ?? 'There are more that couldn’t be read.',
    }
  if (isGone(p)) return { title: 'It isn’t kept any more', description: 'iii cloud keeps a log for 7 days.' }
  if (!p.env().current && !p.env().latest)
    return { title: 'Nothing was sent here yet', description: 'Its log begins with its first version.' }
  if (isNarrow(f)) {
    const what = [
      f.problems ? 'went wrong' : null,
      f.worker ? `is ${f.worker}’s` : null,
      f.search ? `has “${f.search}”` : null,
      f.version ? `is of ${numbered(p, f.version)}` : null,
    ]
    return { title: 'Nothing here', description: `No line of this time ${what.filter((x) => x).join(' and ')}.` }
  }
  if (p.env().status === 'stopped')
    return { title: 'It said nothing', description: 'It is stopped: nobody is there to speak.' }
  return {
    title: 'It said nothing in this time',
    description: 'What a worker prints shows here. A site of files alone has no worker, so it has no log.',
  }
}

export function NothingSaid(props: { place: LogPlace }) {
  const say = () => nothingSaid(props.place, props.place.said().value)
  const f = () => props.place.filter()
  return (
    <EmptyState
      testTag="nothing"
      icon="scroll-text"
      title={say().title}
      description={say().description}
      actions={
        <Button testTag="everything" small visible={isNarrow(f())} onPress={() => props.place.ask(ALL)}>
          Show everything
        </Button>
      }
    />
  )
}

/** Everything that is new, or that went wrong, for an agent. */
export function HandAll(props: { place: LogPlace; fill?: boolean; short?: boolean }) {
  const p = () => props.place
  const all = createMemo(() => worst(p().shown()))
  return (
    <Show when={all().length}>
      <HandButton
        testTag="hand-all"
        label={
          all().length === 1
            ? 'Give it to an agent'
            : `Give the ${grouped(all().length)} ${all()[0]?.state === 'new' && !props.short ? 'new ones ' : ''}to an agent`
        }
        env={p().env()}
        world={p().world}
        problem={() => problemFrom(p(), all())}
        gets={() => getsFrom(p(), all())}
        kind="primary"
        fill={props.fill}
      />
    </Show>
  )
}
/** What goes with sentences, in words. */
const getsFrom = (p: LogPlace, all: readonly Sentence[]): string[] => {
  const n = p.said().value?.compared?.number
  return [
    all.length === 1 ? 'what it says' : `the ${grouped(all.length)} things it says`,
    'when',
    ...(n ? [`what #${n} changed`] : []),
  ]
}

/** How bad it is, as a shape and a word, and who said it. */
export const LevelMark = (props: { level: Level; who: string }) => (
  <>
    <StateMark state={props.level === 'error' ? 'failing' : props.level === 'warn' ? 'part' : 'well'} size={14} />
    <Text role="smallStrong" tone={TONE[props.level]} maxLines={1}>
      {LEVEL[props.level][0].toUpperCase() + LEVEL[props.level].slice(1)}
    </Text>
    <Text role="smallStrong" maxLines={1} weight={1}>
      {props.who}
    </Text>
  </>
)

// ── One sentence ────────────────────────────────────────────────────────────

interface LineRow {
  key: string
  at: number
  style: 'time' | 'dateTime'
  sec: string
  text: string
  tone: Tone
  hue: Hue
  body: string
  hasBody: boolean
  line: SaidLine
}

/** A sentence, what stood in its places, and its lines. */
export function SentenceView(props: {
  place: LogPlace
  sentence: Accessor<Sentence>
  onLine: (line: SaidLine) => void
  /** What a person does about it, over its lines. */
  children?: JSX.Element
}) {
  const p = () => props.place
  const s = () => props.sentence()
  const c = () => p().said().value?.compared ?? null
  const [hole, setHole] = createSignal<number | null>(varied(props.sentence())[0] ?? null)
  const rows = createList<LineRow>({ key: 'key' })
  const [state, setState] = createSignal<{
    cursor: string | null
    busy: boolean
    error: unknown
    capped: Capped | null
    unhidden: string | null
  }>({
    cursor: null,
    busy: true,
    error: null,
    capped: null,
    unhidden: null,
  })
  let over = false
  let turn = 0
  let n = 0
  onCleanup(() => {
    over = true
  })
  /** The window of the reading that counted it: the same lines, however long the page stays open. */
  const span = () => {
    const log = p().said().value
    const gone = s().state === 'gone' && c()?.live
    return log && gone
      ? { from: (c()?.live ?? 0) - (log.to - log.from), to: c()?.live ?? 0 }
      : (log ?? { from: 0, to: 0 })
  }
  /** The person went on to its older lines. */
  let further = false
  const load = async (fresh: boolean) => {
    further = !fresh
    const mine = fresh ? ++turn : turn
    const cursor = fresh ? null : state().cursor
    setState((x) => ({ ...x, busy: true, error: null }))
    try {
      const page = await linesOf(p().env(), s(), span(), p().filter().search, cursor)
      if (over || mine !== turn) return
      const made = page.lines.map((l: SaidLine): LineRow => {
        const body = l.body ? clean(l.body, 4000) : ''
        return {
          key: String(n++),
          at: l.at,
          style: isFar(l.at, now()) ? 'dateTime' : 'time',
          sec: seconds(l.at),
          text: oneLine(l.text, 600),
          tone: TONE[l.level],
          hue: p().hueOf(l.who),
          body,
          hasBody: body.length > 0,
          line: l,
        }
      })
      if (fresh) rows.set(made)
      else rows.splice(rows.items().length, 0, ...made)
      setState({ cursor: page.cursor, busy: false, error: null, capped: page.capped, unhidden: page.unhidden })
    } catch (e) {
      if (!over && mine === turn) setState((x) => ({ ...x, busy: false, error: e }))
    }
  }
  const id = createMemo(() => `${s().id} ${p().filter().search}`)
  createEffect((had: string | null) => {
    const [now, sentence] = [id(), props.sentence()]
    untrack(() => {
      if (now !== had) setHole(varied(sentence)[0] ?? null)
      // It was only counted anew: who went on in it keeps their place.
      if (now !== had || !further) void load(true)
    })
    return now
  }, null)
  return (
    <List
      testTag="sentence"
      weight={1}
      source={rows}
      onEndReached={() => {
        if (state().cursor && !state().busy && !state().error) void load(false)
      }}
      header={
        <Column gap={14} padding={16}>
          <Row gap={8} align="center">
            <LevelMark level={s().level} who={s().who} />
            <IconButton testTag="copy-sentence" icon="copy" label="Copy it" onPress={() => void copy(sayText(s()))} />
            <IconButton testTag="quiet" icon="eye-off" label="Quiet it" onPress={() => hush(p(), s())} />
          </Row>
          <Show
            when={varied(s()).length}
            fallback={
              <Text role="heading" selectable testTag="say">
                {drawnText(s())}
              </Text>
            }
          >
            <Gaps
              testTag="say"
              role="heading"
              parts={sayParts(s())}
              active={hole() === null ? null : String(hole())}
              onSelect={(at: string) => setHole(Number(at))}
            />
          </Show>
          <Show when={hole() !== null && s().holes[hole() as number]}>
            {(h: Accessor<Hole>) => <Values hole={h()} />}
          </Show>
          <When place={p()} sentence={s()} />
          <Text role="small" tone="muted" visible={!!thenAndNow(s())} testTag="then-now">
            {thenAndNow(s()) ?? ''}
          </Text>
          <Show when={state().capped}>{(x: Accessor<Capped>) => <CappedLine capped={x()} />}</Show>
          {props.children}
          <Heading title="ITS LINES" />
          <Unhidden text={state().unhidden} />
        </Column>
      }
      templates={[
        (row: Bound<LineRow>) => (
          <Column gap={2}>
            {/* Over the line: with its day, or in larger text, a time is wider than any column beside it. */}
            <Row gap={8} align="center" padding={[8, 16, 0, 28]}>
              <Timestamp at={row.at} style={row.style} role="codeSmall" tone="muted" />
              <Text role="codeSmall" tone={row.tone} text={row.sec} />
            </Row>
            <ListRow
              testTag="sentence-line"
              title={row.text}
              titleLines={3}
              hue={row.hue}
              trailing={
                <IconButton
                  icon="copy"
                  label="Copy this line"
                  size={28}
                  onPress={(item: LineRow) => void copy(item.hasBody ? `${item.text}\n${item.body}` : item.text)}
                />
              }
              onPress={(item: LineRow) => props.onLine(item.line)}
            />
            <Text
              role="codeSmall"
              tone="muted"
              visible={row.hasBody}
              text={row.body}
              maxLines={4}
              padding={[0, 16, 10, 28]}
            />
          </Column>
        ),
      ]}
      footer={
        <Column padding={16} visible={state().busy || !!state().error}>
          <Show when={state().error} fallback={<Spinner />}>
            {(e) => (
              <Row gap={8} align="center" testTag="lines-error">
                <Text role="small" tone="muted" weight={1}>
                  {`Couldn’t read its lines: ${why(e())}`}
                </Text>
                <Button testTag="lines-again" small kind="outline" onPress={() => void load(rows.items().length === 0)}>
                  Try again
                </Button>
              </Row>
            )}
          </Show>
        </Column>
      }
    />
  )
}

/** The five commonest of a place, and how many there were. */
const Values = (props: { hole: Hole }) => (
  <Column gap={6} testTag="values">
    <Text role="small" tone="muted">
      {`${manyOf(props.hole)}. The commonest:`}
    </Text>
    <Row gap={6} wrap>
      {[
        ...props.hole.fresh.map((v) => ({ ...v, said: ', new here' })),
        ...props.hole.values
          .filter((v) => !props.hole.fresh.some((f) => f.value === v.value))
          .map((v) => ({ ...v, said: '' })),
      ].map((v) => (
        <Chip
          text={`${v.value.slice(0, 60) || '…'}  ×${grouped(v.count)}${v.said}`}
          onPress={() => void copy(v.value)}
        />
      ))}
    </Row>
  </Column>
)

/** When it was said: its first and last time, and how it went between them. */
function When(props: { place: LogPlace; sentence: Sentence }) {
  const s = () => props.sentence
  const log = () => props.place.said().value
  const after = () => sinceLive(s(), log()?.compared ?? null)
  const at = () => (s().state === 'gone' ? s().last : s().first)
  const words = () =>
    s().state === 'gone'
      ? 'Said last at'
      : s().count === 1 && !(log() && atLeast(log() as never, s()))
        ? 'Said once, at'
        : `${saidText(log() ?? null, s()).replace(/^a/, 'A')}, first at`
  return (
    <Column gap={6}>
      <Row gap={4} wrap align="center" testTag="when">
        <Text tone="secondary">{atOrOn(words(), at())}</Text>
        <Timestamp at={at()} style={hourOf(at())} role="code" />
      </Row>
      <Text role="small" tone="muted" visible={!!after()} testTag="after">
        {after() ?? ''}
      </Text>
      <Show when={s().count > 1}>
        <Box width={-1} height={56}>
          <AtMoment at={liveAt(props.place)} span={LINE}>
            <Divider vertical height={56} />
          </AtMoment>
          <Chart
            testTag="sentence-chart"
            kind="bar"
            width={-1}
            height={56}
            series={[[...s().buckets]]}
            tones={[wrong(s().level) ? TONE[s().level] : null]}
            hues={[props.place.hueOf(s().who) === 'none' ? 'blue' : props.place.hueOf(s().who)]}
            zeros
            a11yLabel={`${s().buckets.includes(null) ? 'Not all of it was read. ' : ''}How often, over ${lasting((log()?.to ?? 0) - (log()?.from ?? 0))}`}
          />
        </Box>
        <Text role="small" tone="muted" visible={s().buckets.includes(null)} testTag="not-read">
          Where nothing is drawn, not every line was read.
        </Text>
      </Show>
    </Column>
  )
}

export function HandSentence(props: { place: LogPlace; sentence: Accessor<Sentence>; second?: boolean }) {
  const p = () => props.place
  return (
    <HandButton
      testTag="hand-sentence"
      env={p().env()}
      world={p().world}
      problem={() => problemFrom(p(), [props.sentence()])}
      gets={() => getsFrom(p(), [props.sentence()])}
      kind={props.second ? 'outline' : 'primary'}
      small
    />
  )
}

/** What a person does about a sentence. */
export function SentenceSteps(props: { place: LogPlace; sentence: Accessor<Sentence>; onLines: () => void }) {
  const p = () => props.place
  const guilty = () => props.sentence().state === 'new' && props.sentence().level === 'error'
  return (
    <Row gap={8} align="center" wrap padding={low() ? 0 : [12, 16]} testTag="sentence-steps">
      <Button testTag="in-stream" kind="outline" small icon="scroll-text" onPress={props.onLines}>
        Every line
      </Button>
      <HandSentence place={p()} sentence={props.sentence} second={guilty()} />
      <Show when={guilty()}>
        <BackButton env={p().env()} world={p().world} deployments={p().deployments()} small />
      </Show>
    </Row>
  )
}

// ── Layouts ─────────────────────────────────────────────────────────────────

/** One column of sentences: a phone, and the first page of a fold. */
export function SaidColumn(props: {
  place: LogPlace
  /** Over and under its first words, and gone with them as it scrolls. */
  before?: JSX.Element
  after?: JSX.Element
}) {
  const p = () => props.place
  const parts = createMemo(() => {
    const log = p().said().value
    return log ? sections(p().shown(), log.compared) : []
  })
  return (
    <SaidState place={p()}>
      <SaidList
        place={p()}
        sections={parts}
        header={
          <>
            {props.before}
            <SaidHeader place={p()} over>
              {props.after}
            </SaidHeader>
          </>
        }
        footer={
          <Show when={!parts().length}>
            <NothingSaid place={p()} />
          </Show>
        }
      />
    </SaidState>
  )
}

/** A desk: what only the version before said on the left, what only this one says on the right, its "i" between them. */
export function SaidDesk(props: { place: LogPlace }) {
  const p = () => props.place
  const log = () => p().said().value
  const c = () => log()?.compared
  const told = () => !!log() && !whyUnknown(log() as never)
  const parts = createMemo(() => (log() ? sections(p().shown(), c() ?? null) : []))
  const mine = createMemo(() =>
    p()
      .deployments()
      .find((d) => d.id === c()?.deployment),
  )
  const before = createMemo(() => versionBefore(p().deployments(), c()?.deployment))
  const left = createMemo(() => parts().filter((x) => x.id === 'gone' || x.id === 'same'))
  const right = createMemo(() => parts().filter((x) => x.id !== 'gone' && x.id !== 'same'))
  const Side = (side: { number?: number; message?: string; old?: boolean }) => (
    <Column padding={[12, 16, 0, 16]} gap={2}>
      <Text role="heading" tone={side.old ? 'muted' : 'default'} maxLines={1}>
        {side.number ? `#${side.number}` : side.old ? 'Before' : 'Since'}
      </Text>
      <Text role="small" tone="muted" maxLines={1}>
        {side.message ?? ''}
      </Text>
    </Column>
  )
  return (
    <SaidState place={p()}>
      <Column weight={1}>
        <SaidHeader place={p()} />
        <Show when={parts().length} fallback={<NothingSaid place={p()} />}>
          <Show when={told()} fallback={<SaidList place={p()} sections={parts} />}>
            <Row weight={1} align="stretch" testTag="two-sides">
              <Column weight={1}>
                <SaidList
                  testTag="said-before"
                  place={p()}
                  sections={left}
                  header={<Side old number={before()?.number} message={before()?.message} />}
                />
              </Column>
              <Column align="center" padding={[12, 0, 0, 0]}>
                <Release size="large" state="live" label={`#${c()?.number ?? ''} went live`} />
                <Divider vertical weight={1} />
              </Column>
              <Column weight={1}>
                <SaidList
                  testTag="said-since"
                  place={p()}
                  sections={right}
                  header={<Side number={mine()?.number ?? c()?.number ?? undefined} message={mine()?.message} />}
                  footer={
                    <Text role="small" tone="muted" padding={16} visible={!right().length} testTag="no-news">
                      Everything it says, the version before said too.
                    </Text>
                  }
                />
              </Column>
            </Row>
          </Show>
        </Show>
      </Column>
    </SaidState>
  )
}

/** The worker is stopped, or was never there: said over whatever is left of its log. */
export function Asleep(props: { place: LogPlace }) {
  return (
    <Show when={props.place.env().status === 'stopped'}>
      <StatusPanel
        testTag="stopped"
        variant="warn"
        padding={[8, 16]}
        icon={'circle-pause' as IconName}
        headline="It is stopped"
        detail="This is what it said before. Nothing new comes until it starts again."
      />
    </Show>
  )
}
