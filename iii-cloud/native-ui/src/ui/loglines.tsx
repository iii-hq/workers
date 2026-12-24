/** Every line of a log: the hours above, the lines as they are written, and who speaks. */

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
  type Hue,
  Icon,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  List,
  ListRow,
  Meter,
  onCleanup,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
  type Tone,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { copy } from '../actions'
import { type Env, iso } from '../model/api'
import { ALL, isFar, isNarrow, seconds, timeText, wrong } from '../model/logs'
import { type Feed, newest, queryOf, useFeed } from '../model/logs-feed'
import {
  brokeOf,
  countsText,
  type Facets,
  type Hole,
  type Hour,
  type LogLine,
  type LogRow,
  murmurText,
  readFacets,
  readTally,
  rowsOf,
  slotsOf,
  type Tally,
  tallies,
  troubles,
  wholeLine,
  wrongText,
} from '../model/logs-lines'
import { between, isLive } from '../model/logs-read'
import { sameList } from '../model/same'
import { grouped, HOUR, MINUTE, many, SECOND, why } from '../model/words'
import { type Ask, cloud, envPath, now, OnScreen, sure, useRead, useReads } from '../store'
import { Axis, Marks, type Span } from './clock'
import { cramped, high } from './field'
import { Narrowed, SearchField } from './loghead'
import { isGone, type LogPlace } from './logplace'
import { nothingSaid } from './logsaid'
import { about, atOrOn, hourOf, low, room, TONE, Unhidden } from './parts'
import { Refused } from './until'

/** The bars of the hours above: where each begins, and what was said in it. */
interface Bars {
  span: Span
  every: number
  hour: Hour
  /** Every stretch of it was read: only then can it be said how often it went wrong. */
  whole: boolean
  /** iii cloud refused some of them, or all: what isn't counted is said, and not waited for. */
  refused: 'some' | 'all' | null
}

export interface Stream {
  feed: Feed
  bars: Accessor<Bars>
  /** The bar a person stands at. */
  at: Accessor<number | null>
  toBar: (i: number) => void
  /** To a moment, or to the present. */
  goTo: (at: number | null) => void
  /** To where trouble began: before or after the bar a person stands at. */
  step: (way: -1 | 1) => void
  canStep: (way: -1 | 1) => boolean
  facets: Accessor<Facets | null>
  /** The lines at hand, without the quieted ones. */
  lines: Accessor<readonly LogLine[]>
  hushed: Accessor<number>
  /** What a key does: line by line, the next error, only this voice, the present. */
  key: (id: string) => void
}

export const KEYS = [
  { id: 'next', keys: 'j', label: 'Next line' },
  { id: 'prior', keys: 'k', label: 'Line before' },
  { id: 'error', keys: 'e', label: 'Next error' },
  { id: 'voice', keys: 's', label: 'Only this voice' },
  { id: 'live', keys: 'l', label: 'Pause, or go live' },
] as const

/** Right before the first line of a stretch that went wrong; its beginning where that can't be read. */
export const rightBefore = (e: Env, wrong: JsonObject, from: number, to: number): Promise<number> =>
  newest(e, { ...wrong, since: iso(from), until: iso(to) }, 400)
    .then((got) => (got.lines[0]?.at ?? from + 2 * SECOND) - 2 * SECOND)
    .catch(() => from)

export function useStream(p: LogPlace, from: number | null): Stream {
  const onScreen = useContext(OnScreen)
  /** The lines at hand, in their order or side by side. */
  const lined = () => p.view() === 'lines' || p.view() === 'lanes'
  const looking = createMemo(() => lined() && iii.env.visible && onScreen())
  const feed = useFeed(p.env, p.filter, looking, from)
  const query = createMemo(() => queryOf(p.filter()))

  // ── The hours above ──
  /** Whole stretches of the clock, so that the ones that are over are asked for once. */
  const parts = createMemo(() => {
    const w = p.window()
    const { from, to } = between(w, now())
    const long = Math.max(1, Math.ceil((to - from) / (isLive(w) ? 4 : 3) / HOUR)) * HOUR
    const end = Math.ceil(to / long) * long
    const n = isLive(w) ? Math.round((to - from) / long) + 1 : 3
    return { long, all: Array.from({ length: n }, (_, i) => end - (n - i) * long), last: to }
  })
  const asks = createMemo((): readonly Ask<Tally>[] => {
    if (!lined()) return []
    const { long, all } = parts()
    const e = p.env()
    return all
      .filter((at) => at < now())
      .map((at) => ({
        key: `tally ${e.id} ${at} ${long} ${JSON.stringify(query())}`,
        every: at + long > now() - MINUTE ? 20 * SECOND : HOUR,
        run: async () =>
          sure(
            readTally,
            await cloud(`${envPath(e)}/logs/histogram`, { ...query(), since: iso(at), until: iso(at + long) }),
          ),
      }))
  })
  const read = useReads<Tally>(asks)
  const bars = createMemo((): Bars => {
    const { long, all } = parts()
    const answers = read().values()
    const known = answers.map((k) => k.value)
    const lost = answers.filter((k) => k.error && k.value === null).length
    const one = known.find((t) => t?.every)
    const every = one?.every ?? long / 24
    // The stretches begin where iii cloud's do.
    const phase = (one?.from ?? 0) % every
    const w = between(p.window(), now())
    // Up to now it ends with the present, and begins as many hours before.
    const live = isLive(p.window())
    const to = live ? Math.ceil((w.to - phase) / every) * every + phase : all[all.length - 1] + long
    const count = Math.max(1, Math.round((live ? w.to - w.from : long * all.length) / every))
    const span = { from: to - count * every, to }
    return {
      span,
      every,
      hour: tallies(known, span.from, every, count),
      whole: known.every((t) => t !== null),
      refused: !lost ? null : lost < answers.length ? 'some' : 'all',
    }
  })
  const [stood, setStood] = createSignal<number | null>(from)
  const at = createMemo(() => {
    const { span, every } = bars()
    const t = stood()
    return t === null || t < span.from || t >= span.to ? null : Math.floor((t - span.from) / every)
  })
  createEffect(() => p.stand(lined() && at() !== null))
  const goTo = (t: number | null) => {
    setStood(t)
    p.setLine(null)
    if (t === null) feed.follow()
    else feed.goTo(t)
  }
  let going = 0
  const toBar = (i: number) => {
    const { span, every, hour } = bars()
    const start = span.from + i * every
    const mine = ++going
    const level = hour.error[i] ? 'error' : hour.warn[i] ? 'warn' : null
    setStood(start)
    if (!level) return goTo(start)
    // A stretch has hundreds of lines: it opens right before the first that went wrong.
    void rightBefore(p.env(), { ...query(), level }, start, start + every).then((t) => {
      if (mine !== going) return
      goTo(t)
      setStood(start)
    })
  }
  const next = (way: -1 | 1): number | undefined => {
    const all = troubles(bars().hour)
    const i = at() ?? bars().hour.rest.length
    return way < 0 ? all.filter((x) => x < i).pop() : all.find((x) => x > i)
  }
  // From a fixed time to the last hours: the lines go to the present too.
  createEffect((had: boolean) => {
    const live = isLive(p.window())
    if (live && !had) untrack(() => goTo(null))
    return live
  }, isLive(p.window()))

  // ── Who speaks ──
  const facets = useRead<Facets>(() => {
    if (p.view() === 'said') return null
    const w = p.window()
    // How often each speaks, whoever is asked for.
    const q = queryOf({ ...p.filter(), problems: false, worker: null })
    const e = p.env()
    return {
      key: `facets ${e.id} ${isLive(w) ? w.hours : `${w.from} ${w.to}`} ${JSON.stringify(q)}`,
      every: MINUTE,
      run: async () => {
        const { from, to } = between(w, Date.now())
        return (
          readFacets(await cloud(`${envPath(e)}/logs/facets`, { ...q, since: iso(from), until: iso(to) })) ?? {
            problems: 0,
            voices: [],
            others: 0,
          }
        )
      },
    }
  })

  // ── The lines ──
  const hushed = createMemo(() => {
    const ids = p.quiet.ids()
    return ids.size
      ? new Set(
          feed
            .lines()
            .filter((l) => ids.has(p.sentenceOf(l)?.id ?? ''))
            .map((l) => l.key),
        )
      : new Set<string>()
  })
  const lines = createMemo(() => (hushed().size ? feed.lines().filter((l) => !hushed().has(l.key)) : feed.lines()))
  const walk = (way: -1 | 1, of: (l: LogLine) => boolean = () => true) => {
    const all = lines()
    const i = all.findIndex((l) => l.key === p.line()?.key)
    const from = i < 0 ? (way > 0 ? 0 : all.length - 1) : i + way
    for (let k = from; k >= 0 && k < all.length; k += way) if (of(all[k])) return p.setLine(all[k])
    if (way > 0) feed.newer(true)
    else feed.older()
  }
  return {
    feed,
    bars,
    at,
    toBar,
    goTo,
    step: (way) => {
      const i = next(way)
      if (i !== undefined) toBar(i)
    },
    canStep: (way) => next(way) !== undefined,
    facets: () => facets().value,
    lines,
    hushed: () => hushed().size,
    key: (id) => {
      if (id === 'next') walk(1)
      if (id === 'prior') walk(-1)
      if (id === 'error') walk(1, (l) => l.level === 'error')
      const who = p.line()?.who
      if (id === 'voice' && (who || p.filter().worker !== null))
        p.ask({ worker: p.filter().worker === null && who ? who : null })
      if (id === 'live') feed.live() && feed.stands() !== 'away' && !feed.waiting() ? feed.pause() : goTo(null)
    },
  }
}

// ── The hours above ─────────────────────────────────────────────────────────

const TALL = 44
/** What went wrong, over a line of all the rest; a tap says which stretch. */
export function Trouble(props: {
  hour: Hour
  at: number | null
  onSelect: (i: number) => void
  /** The same scale as another's beside it. */
  max?: number
  testTag: string
}) {
  const bad = createMemo(() => badOf(props.hour))
  const max = () => props.max ?? Math.max(1, ...bad().map((n) => n ?? 0))
  const Layer = (layer: { of: readonly (number | null)[]; tone: Tone; top?: boolean }) => (
    <Chart
      testTag={layer.top ? props.testTag : undefined}
      kind="bar"
      width={-1}
      height={TALL}
      series={[[...layer.of]]}
      tones={[layer.tone]}
      max={max()}
      selected={layer.top ? props.at : null}
      a11yLabel={
        layer.top
          ? props.at === null
            ? `What went wrong, bar by bar: ${heardOf(props.hour)}`
            : `What went wrong, bar by bar. Here: ${countsText(props.hour, props.at)}`
          : undefined
      }
      onSelect={layer.top ? props.onSelect : undefined}
    />
  )
  return (
    <Column gap={2}>
      <Box width={-1} height={TALL}>
        <Layer of={bad()} tone="warning" />
        <Layer of={props.hour.error} tone="danger" top />
      </Box>
      <Chart
        kind="bar"
        width={-1}
        height={10}
        series={[[...props.hour.rest]]}
        tones={['faint']}
        zeros
        a11yLabel="All the other lines"
      />
    </Column>
  )
}
const timesText = (n: number) =>
  n ? `It went wrong ${n === 1 ? 'once' : `${grouped(n)} times`}` : 'Nothing went wrong'
/** The same to be heard, of bars that may not have been counted. */
const heardOf = (h: Hour): string => {
  const n = troubles(h).length
  return n || h.rest.every((x) => x !== null)
    ? timesText(n).toLowerCase()
    : h.rest.some((x) => x !== null)
      ? 'nothing in what was counted'
      : 'not counted'
}
export const badOf = (h: Hour): (number | null)[] => h.error.map((e, i) => (e === null ? null : e + (h.warn[i] ?? 0)))

/** What went wrong over the hours, on a line of all that was said; a tap goes to that moment. */
export function Hours(props: { place: LogPlace; stream: Stream }) {
  const s = () => props.stream
  const hour = () => s().bars().hour
  const live = createMemo(() => {
    const { span } = s().bars()
    return props.place
      .deployments()
      .filter(
        (d) => d.finishedAt !== null && d.status !== 'failed' && d.finishedAt > span.from && d.finishedAt < span.to,
      )
      .slice(0, 4)
  })
  return (
    <Column gap={2}>
      <Marks
        versions={live()}
        span={s().bars().span}
        width={room() === 'phone' ? about(32) : about(32, 0.5)}
        serving={live()[0]?.id ?? null}
      />
      <Trouble testTag="hours-above" hour={hour()} at={s().at()} onSelect={(i) => s().toBar(i)} />
      <Axis span={s().bars().span} at={null} every={s().bars().every} />
    </Column>
  )
}

const overall = (s: Stream): string => {
  const { whole, refused, hour } = s.bars()
  if (whole) return timesText(troubles(hour).length)
  if (!refused) return 'Reading these hours…'
  return refused === 'all' ? 'Couldn’t count these hours' : 'Couldn’t count all of these hours'
}
/** What was said in one bar. */
const barText = (s: Stream, i: number): string =>
  s.bars().refused && typeof s.bars().hour.rest[i] !== 'number'
    ? 'Couldn’t count this time'
    : countsText(s.bars().hour, i)
/** To the trouble before and after where a person stands; always in one place, whatever is said beside them. */
function Steps(props: { stream: Stream }) {
  const s = () => props.stream
  return (
    <>
      <IconButton
        testTag="trouble-before"
        icon="chevron-up"
        label="The trouble before"
        enabled={s().canStep(-1)}
        onPress={() => s().step(-1)}
      />
      <IconButton
        testTag="trouble-after"
        icon="chevron-down"
        label="The trouble after"
        enabled={s().canStep(1)}
        onPress={() => s().step(1)}
      />
    </>
  )
}
/** Both in one line, on a page too low to draw the hours. */
export function Moves(props: { stream: Stream; tight?: boolean }) {
  const s = () => props.stream
  return (
    <Row gap={8} align="center" testTag="moves">
      <Text role="smallStrong" maxLines={1} visible={!props.tight} testTag="moves-text">
        {s().at() === null ? overall(s()) : barText(s(), s().at() as number)}
      </Text>
      <Steps stream={s()} />
    </Row>
  )
}

/** Where a person stands: what went wrong there, and the way to the trouble before and after it. */
export function Standing(props: { place: LogPlace; stream: Stream; tight?: boolean }) {
  const s = () => props.stream
  const start = () => {
    const i = s().at()
    return i === null ? null : s().bars().span.from + i * s().bars().every
  }
  /** The first line that went wrong there, once it is at hand. */
  const first = createMemo(() => {
    const t = start()
    if (t === null) return null
    const here = s()
      .lines()
      .filter((l) => l.at >= t && l.at < t + s().bars().every && wrong(l.level))
    return here.find((l) => l.level === 'error') ?? here[0] ?? null
  })
  const title = createMemo(() => {
    const at = s().at()
    if (at === null) return overall(s())
    const l = first()
    if (!l) return barText(s(), at)
    const [sentence, log] = [props.place.sentenceOf(l), props.place.said().value]
    const time = sentence && log ? timeText(sentence, log, l.at) : null
    return time ? `${wrongText(l)}, ${time}` : wrongText(l)
  })
  return (
    <Column gap={2} testTag="standing">
      <Row gap={8} align="center">
        <Row gap={6} align="center" weight={1}>
          <Timestamp
            visible={start() !== null}
            at={first()?.at ?? start()}
            style={isFar(start() ?? now(), now()) ? 'dateTime' : 'time'}
            role="codeSmall"
            tone="muted"
          />
          <Text role="small" tone="muted" weight={1} maxLines={1}>
            {start() === null
              ? `In the last ${isLive(props.place.window()) ? many((props.place.window() as { hours: number }).hours, 'hour') : 'hours'}`
              : first()
                ? countsText(s().bars().hour, s().at() as number)
                : ''}
          </Text>
        </Row>
        <Steps stream={s()} />
      </Row>
      {/* The last of them: it takes one line or three, and moves nothing a finger is on. */}
      <Text role="title" size={room() === 'phone' ? 28 : props.tight ? 20 : 26} maxLines={3} testTag="standing-title">
        {title()}
      </Text>
    </Column>
  )
}

// ── The lines ───────────────────────────────────────────────────────────────

/** The bar of a murmur: two dp a line, and no longer than this. */
const WIDE = 130
/** `34.702` before a line, whole in twice the text too. */
const SEC = 82
/** What stands between the lines (0: a minute, a silence, what got lost), a line, what is routine, the line that broke it. */
interface Shown {
  key: string
  kind: 0 | 1 | 2 | 3
  isMinute: boolean
  isNote: boolean
  at: number
  style: 'time' | 'dateTime'
  sec: string
  text: string
  tone: Tone
  /** Its level, on its time. */
  mark: Tone
  who: string
  named: boolean
  hue: Hue
  times: string
  many: boolean
  selected: boolean
  /** A row of a desk, the line that broke it on anything smaller, and the air around each. */
  desk: boolean
  stood: boolean
  pad: Padding
  most: number
  role: LineRole
  counts: number[]
  wide: number
  hues: Hue[]
}
type LineRole = 'body' | 'strong' | 'title'
type Padding = [number, number, number, number]
const EMPTY: Omit<Shown, 'key' | 'kind'> = {
  isMinute: false,
  isNote: false,
  at: 0,
  style: 'time',
  sec: '',
  text: '',
  tone: 'default',
  mark: 'muted',
  who: '',
  named: false,
  hue: 'none',
  times: '',
  many: false,
  selected: false,
  desk: false,
  stood: false,
  pad: [0, 0, 0, 0],
  most: 3,
  role: 'body',
  counts: [],
  wide: WIDE,
  hues: [],
}
/** What it says is as big as how much it matters: the line that broke it, the one that is open, any other. */
const roleOf = (r: LogRow | undefined, open: boolean): LineRole =>
  r?.kind === 'line' && r.broke ? 'title' : open ? 'strong' : 'body'
/** `desk`: read line by line; anywhere else a line is as tall as a finger, and its text stands further in. */
function shownOf(p: LogPlace, r: LogRow, desk: boolean): Shown {
  const inside = desk ? 178 : SEC + 42
  if (r.kind === 'minute')
    return {
      ...EMPTY,
      key: r.key,
      kind: 0,
      isMinute: true,
      at: r.at,
      style: isFar(r.at, now()) ? 'dateTime' : 'time',
    }
  if (r.kind === 'note')
    return { ...EMPTY, key: r.key, kind: 0, isNote: true, text: r.text, tone: r.tone, pad: [12, 16, 12, inside] }
  if (r.kind === 'murmur')
    return {
      ...EMPTY,
      key: r.key,
      kind: 2,
      pad: [2, 16, 2, inside],
      text: murmurText(r),
      times: grouped(r.lines),
      counts: r.each,
      hues: r.who.map(p.hueOf),
      wide: Math.max(4, Math.min(WIDE, r.lines * 2)),
    }
  const l = r.line
  return {
    ...EMPTY,
    key: r.key,
    // The catalogue's row has one size of text and is as tall as a finger: neither for a desk nor for the line that broke it.
    kind: desk || r.broke ? 3 : 1,
    desk,
    stood: !desk,
    pad: desk ? [5, 16, 5, 16] : [10, 16, 10, 14],
    most: desk ? 3 : 6,
    at: l.at,
    sec: seconds(l.at),
    text: r.text,
    tone: wrong(l.level) ? 'default' : 'secondary',
    mark: TONE[l.level],
    who: l.who,
    named: r.named,
    hue: p.hueOf(l.who),
    times: `×${grouped(r.times)}`,
    many: r.times > 1,
    selected: untrack(p.line)?.key === r.key,
    role: roleOf(r, untrack(p.line)?.key === r.key),
  }
}

/** The most columns side by side, and the fields of a row each of them reads. */
const LANES = [0, 1, 2, 3, 4] as const
type Cells = Record<string, string | boolean>
/** What is routine, in a column too narrow for a drawing: a bar as long as it is many, and how many. */
const barOf = (lines: number) => `${'▂'.repeat(Math.max(1, Math.min(10, Math.round(lines / 6))))} ${grouped(lines)}`
function cellsOf(cells: readonly (LogRow | null)[]): Cells {
  const out: Cells = {}
  for (const i of LANES) {
    const r = cells[i]
    const line = r?.kind === 'line' ? r : null
    out[`t${i}`] = !r
      ? ''
      : line
        ? `${line.text}${line.times > 1 ? `  ×${grouped(line.times)}` : ''}`
        : r.kind === 'murmur'
          ? barOf(r.lines)
          : r.kind === 'note'
            ? r.text
            : ''
    out[`m${i}`] = line
      ? wrong(line.line.level)
        ? TONE[line.line.level]
        : 'secondary'
      : r?.kind === 'note'
        ? r.tone
        : 'faint'
    out[`r${i}`] = line?.broke ? 'title' : r?.kind === 'note' ? 'strong' : 'small'
  }
  return out
}

/** The rows of some lines, as a List draws them: one for each, or a moment with a column for each voice. */
export function useRows(
  p: LogPlace,
  lines: Accessor<readonly LogLine[]>,
  holes: Accessor<readonly Hole[]>,
  /** Some of the lines of that time were left out. */
  thinned: Accessor<boolean>,
  lanes: readonly string[] | null = null,
  /** They begin at a moment a person went to. */
  opened: Accessor<boolean> = () => true,
) {
  const rows = createList<Shown>({ key: 'key', kind: 'kind' })
  const byKey = new Map<string, LogRow>()
  const [open, setOpen] = createSignal<ReadonlySet<string>>(new Set())
  const unfold = (key: string) =>
    setOpen((had) => {
      const next = new Set(had)
      if (!next.delete(key)) next.add(key)
      return next
    })
  createEffect(() => {
    p.names()
    // A page that is turned keeps the list, and the place in it: only how a row is drawn changes.
    const desk = room() === 'desk'
    const { search, problems } = p.filter()
    const all = lines()
    const opts = {
      folded: !search,
      open: open(),
      holes: holes(),
      whole: !problems && !thinned(),
      // Told from all the voices: what one says because another fell began nothing.
      broke: search ? undefined : brokeOf(all, opened()),
    }
    const made = lanes ? slotsOf(all, lanes, opts) : rowsOf(all, opts)
    untrack(() => {
      byKey.clear()
      rows.set(
        made.map((r) => {
          if (r.kind !== 'slot') {
            byKey.set(r.key, r)
            return shownOf(p, r, desk)
          }
          r.cells.forEach((cell, i) => {
            if (cell) byKey.set(`${r.key} ${i}`, cell)
          })
          // A silence has no time of its own.
          const spoken = r.cells.some((cell) => cell && cell.kind !== 'note')
          return { ...EMPTY, key: r.key, kind: 1, sec: spoken ? seconds(r.at) : '', ...cellsOf(r.cells) }
        }),
      )
    })
  })
  createEffect((had: string | null) => {
    const key = p.line()?.key ?? null
    if (had !== key) {
      if (had) rows.update(had, { selected: false, role: roleOf(byKey.get(had), false) })
      if (key) rows.update(key, { selected: true, role: roleOf(byKey.get(key), true) })
    }
    return key
  }, null)
  const lineAt = (key: string): LogLine | undefined => {
    const r = byKey.get(key)
    return r?.kind === 'line' ? r.line : undefined
  }
  /** A line opens beside the others; what is routine opens where it stands. */
  const pick = (key: string) => {
    const line = lineAt(key)
    // Where the answer stands beside the lines, the same tap takes it away.
    if (line) p.setLine(room() !== 'phone' && p.line()?.key === line.key ? null : line)
    else if (byKey.get(key)?.kind === 'murmur') unfold(byKey.get(key)?.key ?? '')
  }
  const Many = (at: { row: Bound<Shown>; desk?: boolean }) => (
    <Button
      kind="ghost"
      small
      testTag="each"
      height={at.desk ? 22 : undefined}
      visible={at.row.many}
      a11yLabel="Show each of them"
      onPress={(item: Shown) => unfold(item.key)}
      text={at.row.times}
    />
  )
  const templates = [
    (row: Bound<Shown>) => (
      <Column>
        <Row padding={[14, 16, 4, 16]} visible={row.isMinute}>
          <Timestamp at={row.at} style={row.style} role="codeSmall" tone="secondary" />
        </Row>
        <Text
          testTag="between"
          role="strong"
          tone={row.tone}
          text={row.text}
          visible={row.isNote}
          padding={lanes ? [12, 16, 12, 84] : row.pad}
        />
      </Column>
    ),
    (row: Bound<Shown>) =>
      lanes ? (
        <Row align="stretch" padding={[0, 16]}>
          <Text role="codeSmall" tone="muted" text={row.sec} width={58} padding={[5, 0]} />
          {lanes.map((_, i) => (
            <>
              <Divider vertical />
              <Column weight={1} padding={[4, 10]}>
                <Text
                  testTag={`lane-${i}`}
                  role={(row as unknown as Record<string, Bound<{ x: LineRole }>['x']>)[`r${i}`]}
                  maxLines={6}
                  tone={(row as unknown as Record<string, Bound<{ x: Tone }>['x']>)[`m${i}`]}
                  text={(row as unknown as Record<string, Bound<{ x: string }>['x']>)[`t${i}`]}
                  onPress={(item: Shown) => pick(`${item.key} ${i}`)}
                  onLongPress={(item: Shown) => void lineMenu(p, lineAt(`${item.key} ${i}`))}
                />
              </Column>
            </>
          ))}
        </Row>
      ) : (
        <ListRow
          testTag="line-row"
          title={row.text}
          titleLines={3}
          tone={row.tone}
          hue={row.hue}
          selected={row.selected}
          onPress={(item: Shown) => pick(item.key)}
          onLongPress={(item: Shown) => void lineMenu(p, lineAt(item.key))}
          leading={
            <Column width={SEC}>
              <Text role="codeSmall" tone={row.mark} text={row.sec} />
              <Text role="codeSmall" tone="muted" maxLines={1} visible={row.named} text={row.who} />
            </Column>
          }
          trailing={<Many row={row} />}
        />
      ),
    (row: Bound<Shown>) => (
      <Row gap={10} align="center" padding={row.pad}>
        <Meter width={row.wide} thickness={5} values={row.counts} hues={row.hues} />
        {/* Only how many: words here would read as something that happened. */}
        <Text
          testTag="murmur"
          role="codeSmall"
          tone="faint"
          weight={1}
          align={room() === 'phone' ? 'end' : 'start'}
          maxLines={1}
          text={row.times}
          a11yLabel={row.text}
          onPress={(item: Shown) => pick(item.key)}
        />
      </Row>
    ),
    (row: Bound<Shown>) => (
      <Row gap={10} align="start" padding={row.pad}>
        <Text role="codeSmall" tone={row.mark} text={row.sec} width={50} visible={row.desk} />
        <Row gap={8} width={92} align="center" visible={row.desk}>
          <StatusDot hue={row.hue} visible={row.named} />
          <Text role="smallStrong" maxLines={1} weight={1} visible={row.named} text={row.who} />
        </Row>
        <Row width={SEC + 18} visible={row.stood}>
          <Column width={16} padding={[4, 0, 0, 0]}>
            <StatusDot hue={row.hue} />
          </Column>
          <Column width={SEC}>
            <Text role="codeSmall" tone={row.mark} text={row.sec} />
            <Text role="codeSmall" tone="muted" maxLines={1} text={row.who} />
          </Column>
        </Row>
        <Text
          testTag="line-row"
          weight={1}
          maxLines={row.most}
          role={row.role}
          tone={row.tone}
          text={row.text}
          onPress={(item: Shown) => pick(item.key)}
          onLongPress={(item: Shown) => void lineMenu(p, lineAt(item.key))}
        />
        <Many row={row} desk />
        <Icon name="chevron-right" tone="muted" size={16} visible={row.selected} />
      </Row>
    ),
  ]
  return { rows, templates }
}

/** From so wide on, every environment stands down the side of a log too. */
export const SIDE = 1280
/** So wide is a column of a voice at least, with the panel of a line beside them all. */
const LANE = 130
/** So high is a row at least, and so much of the page the lines have at most. */
const [LEAST, LINES] = [28, 0.7]
/** Every line in its order, or side by side with a column for each voice. */
export function Lines(props: { place: LogPlace; stream: Stream; lanes?: boolean }) {
  const p = () => props.place
  const s = () => props.stream
  const f = () => s().feed
  const all = createMemo(() => s().facets()?.voices ?? [])
  const voices = createMemo<readonly string[]>(
    () => {
      if (!props.lanes) return []
      const one = p().filter().worker
      // As many with a line open as without: a column that comes or goes would take the place a person reads at.
      const wide = Math.floor((iii.env.width - (iii.env.width >= SIDE ? 698 : 450)) / LANE)
      return one !== null
        ? [one]
        : all()
            .map((v) => v.who)
            .slice(0, Math.min(LANES.length, Math.max(2, wide)))
    },
    [],
    { equals: sameList },
  )
  const Rows = (at: { live: boolean }) => {
    const { rows, templates } = useRows(
      p(),
      s().lines,
      f().holes,
      () => s().hushed() > 0,
      props.lanes ? voices() : null,
      () => f().at().at !== null,
    )
    /** The list asks once for so many rows, and a page of what is routine may add none: it goes on until one is there. */
    let had = -1
    let more = 0
    const ask = () => {
      had = rows.items().length
      f().start(had * LEAST < high() * LINES)
    }
    const reach = () => {
      more = 4
      ask()
    }
    createEffect(() => {
      if (f().busy() || had < 0) return
      untrack(() => {
        const none = rows.items().length === had
        had = -1
        if (none && !f().first() && !f().error() && more-- > 0) ask()
      })
    })
    const failed = () => (f().busy() ? null : f().failed() === 'older')
    return (
      <List
        testTag="lines"
        weight={1}
        source={rows}
        // Anchored at its end it asks for what is older by itself, and keeps the place.
        anchor={at.live && !f().down() ? 'bottom' : 'top'}
        onStartReached={at.live ? reach : undefined}
        onEndReached={() => f().newer()}
        header={
          // Nothing stands over the first line while there are more: the list would keep its place by that, and jump.
          <Show when={rows.items().length && (f().first() || failed() || !at.live || f().down())}>
            <Row gap={8} align="center" justify="center" padding={8}>
              <Show
                when={!f().first()}
                fallback={
                  <Text role="small" tone="faint" testTag="the-first">
                    Nothing older is kept
                  </Text>
                }
              >
                <Text role="small" tone="warning" weight={1} visible={!!failed()} testTag="older-failed">
                  {`Couldn’t read the lines before: ${why(f().error())}`}
                </Text>
                <Button testTag="older" kind="ghost" small loading={f().busy() === 'older'} onPress={() => f().older()}>
                  {failed() ? 'Try again' : 'Earlier lines'}
                </Button>
              </Show>
            </Row>
          </Show>
        }
        empty={<NoLines place={p()} stream={s()} />}
        footer={
          <Column
            padding={[8, 16, 16, 16]}
            visible={!!rows.items().length && (!f().live() || (!!f().error() && !failed()))}
          >
            <Show
              when={failed() ? null : f().error()}
              fallback={
                <Text role="small" tone="faint" testTag="the-last" visible={f().last() && !f().busy()}>
                  This is the newest
                </Text>
              }
            >
              {(e) => (
                <Row gap={8} align="center" testTag="lines-old">
                  <Text role="small" tone="warning" weight={1}>
                    {`Couldn’t read more: ${why(e())}`}
                  </Text>
                  <Button testTag="more" kind="outline" small onPress={() => f().newer(true)}>
                    Try again
                  </Button>
                </Row>
              )}
            </Show>
          </Column>
        }
        templates={templates}
      />
    )
  }
  // Each beginning has a list of its own, with its first lines in it: it opens at its end in the present, and at its
  // beginning at a moment. One that is there before its lines would be drawn at its top first.
  const lists = createMemo(() => [{ begun: f().begun(), voices: voices() }])
  return (
    <Column weight={1}>
      <Show when={props.lanes}>
        <Row padding={[10, 16, 6, 16]} testTag="lanes">
          <Column width={58} />
          <For each={voices()}>
            {(who) => (
              <Row weight={1} gap={8} align="center" padding={[0, 10]}>
                <StatusDot hue={p().hueOf(who)} />
                <Text role="smallStrong" maxLines={1}>
                  {who}
                </Text>
                <Text role="codeSmall" tone="muted" maxLines={1} weight={1}>
                  {grouped(all().find((v) => v.who === who)?.count ?? 0)}
                </Text>
              </Row>
            )}
          </For>
        </Row>
        <Text
          role="small"
          tone="muted"
          padding={[0, 16, 6, 74]}
          testTag="more-voices"
          visible={p().filter().worker === null && all().length > voices().length}
        >
          {`${many(all().length - voices().length, 'more voice')} below: pick one to read it alone`}
        </Text>
        <Divider />
      </Show>
      <For each={lists()}>{() => <Rows live={untrack(f().at).at === null} />}</For>
    </Column>
  )
}

/** Nothing at hand: it reads, it couldn't, or nothing was said. */
function NoLines(props: { place: LogPlace; stream: Stream }) {
  const f = () => props.stream.feed
  const say = () => nothingSaid(props.place)
  const narrowed = () => isNarrow(props.place.filter())
  return (
    <Show
      when={f().busy() !== 'first'}
      fallback={
        <Column padding={32} align="center" testTag="lines-reading">
          <Spinner />
        </Column>
      }
    >
      <Show
        when={f().error()}
        fallback={
          <EmptyState
            testTag="no-lines"
            icon="scroll-text"
            title={say().title}
            description={
              !narrowed() && f().at().at !== null && !isGone(props.place)
                ? 'No line was written after this moment.'
                : say().description
            }
            actions={
              <Button testTag="all-lines" small visible={narrowed()} onPress={() => props.place.ask(ALL)}>
                Show everything
              </Button>
            }
          />
        }
      >
        <Refused
          error={f().error()}
          testTag="lines-failed"
          icon="scroll-text"
          title="Couldn’t read the log"
          onAgain={() => f().again()}
        />
      </Show>
    </Show>
  )
}

async function lineMenu(p: LogPlace, l: LogLine | undefined): Promise<void> {
  if (!l) return
  const s = p.sentenceOf(l)
  const i = await iii.ui.actionMenu(null, {
    title: l.who,
    actions: [
      { label: 'Copy it', icon: 'copy' },
      { label: `Only ${l.who}`, icon: 'list-filter' },
      ...(s ? [{ label: 'Quiet it', icon: 'eye-off' as const }] : []),
    ],
  })
  if (i === 0) await copy(wholeLine(l))
  if (i === 1) p.ask({ worker: l.who })
  if (i === 2 && s) p.quiet.hush(s.id)
}

// ── Under them ──────────────────────────────────────────────────────────────

/** Who speaks, how often; a tap leaves only that voice, another brings the rest back. */
export function Voices(props: {
  place: LogPlace
  stream: Stream
  onSearch?: () => void
  /** Before them, in the same line. */
  first?: JSX.Element
}) {
  const p = () => props.place
  const all = () => props.stream.facets()
  const one = () => p().filter().worker
  /** One that is asked for and said nothing is still there to be let go. */
  const voices = createMemo(() => {
    const had = all()?.voices ?? []
    return one() !== null && !had.some((v) => v.who === one()) ? [{ who: one() as string, count: 0 }, ...had] : had
  })
  return (
    <Scroll axis="horizontal" gap={8} testTag="voices" padding={low() ? 0 : [8, 16]}>
      <Row gap={8} align="center">
        {props.first}
        <Show when={props.onSearch}>
          {(open) => (
            <Show when={!p().filter().search}>
              <Chip testTag="search" text="Search" icon="search" onPress={() => open()()} />
            </Show>
          )}
        </Show>
        <Narrowed place={p()} but={props.onSearch ? ['worker', 'problems'] : ['worker', 'problems', 'words']} />
        <Chip
          testTag="problems"
          text={`Problems ${all() ? grouped(all()?.problems ?? 0) : ''}`.trim()}
          icon="triangle-alert"
          selected={p().filter().problems}
          onPress={() => p().ask({ problems: !p().filter().problems })}
        />
        <For each={voices()}>
          {(v) => (
            <Chip
              testTag={`voice:${v.who}`}
              text={`${v.who} ${grouped(v.count)}`}
              hue={p().hueOf(v.who)}
              selected={one() === v.who}
              onPress={() => p().ask({ worker: one() === v.who ? null : v.who })}
            />
          )}
        </For>
        <Text role="small" tone="faint" visible={!!all()?.others}>
          {`and ${many(all()?.others ?? 0, 'more worker')}`}
        </Text>
      </Row>
    </Scroll>
  )
}

/** Whether it follows the present, or since when it doesn't, and what waits below. */
export function LiveBar(props: { place: LogPlace; stream: Stream; tight?: boolean; onShort?: () => void }) {
  const f = () => props.stream.feed
  // What was just written is on its way to the screen: only what stays below for a moment waits.
  const [waits, setWaits] = createSignal(false)
  createEffect(() => {
    if (!f().waiting()) return void setWaits(false)
    const soon = setTimeout(() => setWaits(true), 600)
    onCleanup(() => clearTimeout(soon))
  })
  const stopped = () => props.place.env().status === 'stopped'
  /** The moment it stands at: the one a person went to, or the newest line when it was paused. */
  const paused = createMemo(() => {
    if (stopped() || f().live()) return null
    const had = untrack(f().lines)
    return f().at().at ?? had[had.length - 1]?.at ?? now()
  })
  const phone = () => room() === 'phone'
  /** On a phone the words take the whole line; beside an open line there is no room to read what one types. */
  const searching = () => phone() && props.place.typing()
  const field = () => searching() || (!phone() && !props.tight)
  /** What is seen is the newest there is. */
  const newest = () => f().stands() === 'end' || !f().lines().length
  const follows = () => f().live() && f().stands() !== 'away' && !(waits() && f().waiting() > 0)
  const small = () =>
    [
      waits() && f().waiting() ? many(f().waiting(), 'new line') : null,
      props.stream.hushed() ? `${grouped(props.stream.hushed())} quiet` : null,
    ]
      .filter((x) => x)
      .join(' · ')
  const Following = () => (
    <>
      <Row gap={6} align="center">
        <StatusDot testTag="following-dot" tone="ok" visible={f().live() && !!f().how() && newest()} />
        <Text role="smallStrong" maxLines={1} testTag="follows">
          {stopped()
            ? 'It is stopped'
            : paused() !== null
              ? atOrOn('Paused at', paused())
              : f().stands() === 'away'
                ? 'Earlier lines'
                : !newest() || !f().how()
                  ? 'Connecting…'
                  : f().how() === 'asked'
                    ? 'Live, every 5 s'
                    : 'Live'}
        </Text>
        <Timestamp
          testTag="paused-at"
          visible={paused() !== null}
          at={paused()}
          style={hourOf(paused())}
          role="smallStrong"
        />
      </Row>
      <Text role="small" tone="muted" maxLines={1} visible={!!small()} testTag="waits">
        {small()}
      </Text>
    </>
  )
  return (
    <Row gap={10} align="center" padding={low() ? [4, 16] : [8, 16]} testTag="live-bar">
      <Show when={!searching() && props.onShort}>
        {(short) => (
          <Button testTag="in-short" kind="outline" small onPress={() => short()()}>
            In short
          </Button>
        )}
      </Show>
      {/* A column of words beside anything has a weight: without one a phone gives it the whole line. */}
      <Show when={!searching()}>
        <Column weight={1} testTag="following">
          <Show when={low()} fallback={<Following />}>
            <Voices
              place={props.place}
              stream={props.stream}
              onSearch={() => props.place.setTyping(true)}
              first={<Following />}
            />
          </Show>
        </Column>
      </Show>
      <Show when={field()}>
        <SearchField place={props.place} weight={2} />
      </Show>
      <Show
        when={!searching()}
        fallback={
          <IconButton
            testTag="search-close"
            icon="x"
            label="Don’t search"
            onPress={() => {
              props.place.ask({ search: '' })
              props.place.setTyping(false)
            }}
          />
        }
      >
        <Show
          when={follows()}
          fallback={
            <Button
              testTag="live"
              kind="primary"
              small
              icon="arrow-down"
              enabled={!stopped()}
              keys={room() === 'desk' ? 'l' : undefined}
              onPress={() => props.stream.key('live')}
            >
              Go live
            </Button>
          }
        >
          <Button
            testTag="pause"
            kind="outline"
            small
            icon="pause"
            keys={room() === 'desk' ? 'l' : undefined}
            onPress={() => f().pause()}
          >
            Pause
          </Button>
        </Show>
      </Show>
    </Row>
  )
}

const VEILED = 'An older iii app gets new lines with secrets as [redacted]. Update it to read them whole.'
/** The hours, the lines, who speaks. */
export function StreamColumn(props: {
  place: LogPlace
  stream: Stream
  lanes?: boolean
  /** A line stands open beside it, and little room is left. */
  tight?: boolean
  /** Back to what it says in short, where no tabs offer it. */
  onShort?: () => void
}) {
  const unhidden = () =>
    [props.place.said().value?.unhidden, props.stream.feed.veiled() ? VEILED : null].filter(Boolean).join(' ')
  /** The lines have at least half of the page: too low for the hours, or a keyboard may stand in it. */
  const bare = () => low() || cramped() || (room() === 'phone' && props.place.typing())
  return (
    <Column weight={1}>
      <Column gap={8} padding={[4, 16, 8, 16]} visible={!bare() || !!unhidden()}>
        <Show when={!bare()}>
          <Hours place={props.place} stream={props.stream} />
          <Standing place={props.place} stream={props.stream} tight={props.tight} />
        </Show>
        <Unhidden text={unhidden()} />
      </Column>
      <Divider />
      <Lines place={props.place} stream={props.stream} lanes={props.lanes} />
      <Divider />
      <Show when={!bare()}>
        <Voices
          place={props.place}
          stream={props.stream}
          onSearch={room() === 'phone' ? () => props.place.setTyping(true) : undefined}
        />
      </Show>
      <LiveBar place={props.place} stream={props.stream} tight={props.tight} onShort={props.onShort} />
    </Column>
  )
}
