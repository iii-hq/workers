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
import { iso } from '../model/api'
import { isFar, seconds, wrong } from '../model/logs'
import { type Feed, newest, queryOf, useFeed } from '../model/logs-feed'
import {
  countsText,
  type Facets,
  type Hour,
  type LogLine,
  type LogRow,
  murmurText,
  readFacets,
  readTally,
  rowsOf,
  type Tally,
  tallies,
  troubles,
} from '../model/logs-lines'
import { between, isLive } from '../model/logs-read'
import { grouped, HOUR, MINUTE, many, SECOND, why } from '../model/words'
import { type Ask, cloud, envPath, now, OnScreen, useRead, useReads } from '../store'
import { AtMoment, Axis, type Span } from './clock'
import { copy, type LogPlace } from './logplace'
import { nothingSaid, TONE } from './logsaid'
import { room } from './parts'
import { Release } from './release'

/** The bars of the hours above: where each begins, and what was said in it. */
interface Bars {
  span: Span
  every: number
  hour: Hour
  /** Every stretch of it was read: only then can it be said how often it went wrong. */
  whole: boolean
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
  open: Accessor<ReadonlySet<string>>
  unfold: (key: string) => void
  /** What a key does: line by line, the next error, only this voice, the present. */
  key: (id: string) => void
}

export const KEYS = [
  { id: 'next', keys: 'j', label: 'Next line' },
  { id: 'prior', keys: 'k', label: 'Line before' },
  { id: 'error', keys: 'e', label: 'Next error' },
  { id: 'voice', keys: 's', label: 'Only this voice' },
  { id: 'live', keys: 'l', label: 'Live' },
] as const

export function useStream(p: LogPlace, from: number | null): Stream {
  const onScreen = useContext(OnScreen)
  const looking = createMemo(() => p.view() === 'lines' && iii.env.visible && onScreen())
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
    if (p.view() !== 'lines') return []
    const { long, all } = parts()
    const e = p.env()
    return all
      .filter((at) => at < now())
      .map((at) => ({
        key: `tally ${e.id} ${at} ${long} ${JSON.stringify(query())}`,
        every: at + long > now() - MINUTE ? 20 * SECOND : HOUR,
        run: async () =>
          readTally(
            await cloud(`${envPath(e)}/logs/histogram`, { ...query(), since: iso(at), until: iso(at + long) }),
          ) ?? { from: at, every: 0, rest: [], warn: [], error: [] },
      }))
  })
  const read = useReads<Tally>(asks)
  const bars = createMemo((): Bars => {
    const { long, all } = parts()
    const known = read()
      .values()
      .map((k) => k.value)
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
    return { span, every, hour: tallies(known, span.from, every, count), whole: known.every((t) => t !== null) }
  })
  const [stood, setStood] = createSignal<number | null>(from)
  const at = createMemo(() => {
    const { span, every } = bars()
    const t = stood()
    return t === null || t < span.from || t >= span.to ? null : Math.floor((t - span.from) / every)
  })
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
    void newest(p.env(), { ...query(), level, since: iso(start), until: iso(start + every) }, 400)
      .then((got) => (got.lines[0]?.at ?? start + 2 * SECOND) - 2 * SECOND)
      .catch(() => start)
      .then((t) => {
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
    if (p.view() !== 'lines') return null
    const w = p.window()
    const q: JsonObject = p.filter().search ? queryOf({ problems: false, worker: null, search: p.filter().search }) : {}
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
  const [open, setOpen] = createSignal<ReadonlySet<string>>(new Set())
  const walk = (way: -1 | 1, of: (l: LogLine) => boolean = () => true) => {
    const all = lines()
    const i = all.findIndex((l) => l.key === p.line()?.key)
    const from = i < 0 ? (way > 0 ? 0 : all.length - 1) : i + way
    for (let k = from; k >= 0 && k < all.length; k += way) if (of(all[k])) return p.setLine(all[k])
    if (way > 0) feed.newer()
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
    open,
    unfold: (key) =>
      setOpen((had) => {
        const next = new Set(had)
        if (!next.delete(key)) next.add(key)
        return next
      }),
    key: (id) => {
      if (id === 'next') walk(1)
      if (id === 'prior') walk(-1)
      if (id === 'error') walk(1, (l) => l.level === 'error')
      const who = p.line()?.who
      if (id === 'voice' && (who || p.filter().worker !== null))
        p.ask({ worker: p.filter().worker === null && who ? who : null })
      if (id === 'live') feed.live() && !feed.waiting() ? feed.pause() : goTo(null)
    },
  }
}

// ── The hours above ─────────────────────────────────────────────────────────

const TALL = 44
/** What went wrong over the hours, on a line of all that was said; a tap goes to that moment. */
export function Hours(props: { place: LogPlace; stream: Stream }) {
  const s = () => props.stream
  const hour = () => s().bars().hour
  const bad = createMemo(() => hour().error.map((e, i) => (e === null ? null : e + (hour().warn[i] ?? 0))))
  const most = createMemo(() => Math.max(1, ...bad().map((n) => n ?? 0)))
  const live = createMemo(() => {
    const { span } = s().bars()
    return props.place
      .deployments()
      .filter(
        (d) => d.finishedAt !== null && d.status !== 'failed' && d.finishedAt > span.from && d.finishedAt < span.to,
      )
      .slice(0, 4)
  })
  const Layer = (layer: { of: readonly (number | null)[]; tone: Tone; top?: boolean }) => (
    <Chart
      testTag={layer.top ? 'hours-above' : undefined}
      kind="bar"
      width={-1}
      height={TALL}
      series={[[...layer.of]]}
      tones={[layer.tone]}
      max={most()}
      selected={layer.top ? s().at() : null}
      a11yLabel={layer.top ? `Problems, ${countsText(hour(), s().at() ?? hour().rest.length - 1)}` : undefined}
      onSelect={layer.top ? (i: number) => s().toBar(i) : undefined}
    />
  )
  return (
    <Column gap={2}>
      <Box width={-1} height={TALL + 26}>
        <For each={live()}>
          {(d) => (
            <AtMoment at={d.finishedAt} span={s().bars().span}>
              <Column align="center">
                <Text role="codeSmall" tone="muted" maxLines={1}>
                  {`#${d.number}`}
                </Text>
                <Release state={d === live()[0] ? 'live' : 'past'} label={`#${d.number} went live here`} />
              </Column>
            </AtMoment>
          )}
        </For>
        <Column padding={[26, 0, 0, 0]}>
          <Box width={-1} height={TALL}>
            <Layer of={bad()} tone="warning" />
            <Layer of={hour().error} tone="danger" top />
          </Box>
        </Column>
      </Box>
      <Chart
        kind="bar"
        width={-1}
        height={10}
        series={[[...hour().rest]]}
        tones={['faint']}
        zeros
        a11yLabel="All the other lines"
      />
      <Axis span={s().bars().span} at={null} every={s().bars().every} />
    </Column>
  )
}

/** Where a person stands: what went wrong there, and the way to the trouble before and after it. */
export function Standing(props: { place: LogPlace; stream: Stream }) {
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
  const times = createMemo(() => troubles(s().bars().hour).length)
  return (
    <Row gap={8} align="center" testTag="standing">
      <Column weight={1} gap={2}>
        <Text role="strong" maxLines={2}>
          {start() === null
            ? !s().bars().whole
              ? 'Reading these hours…'
              : times()
                ? `It went wrong ${times() === 1 ? 'once' : `${grouped(times())} times`}`
                : 'Nothing went wrong'
            : first()
              ? `${first()?.who}: ${first()?.text}`
              : countsText(s().bars().hour, s().at() as number)}
        </Text>
        <Row gap={6} align="center">
          <Timestamp
            visible={start() !== null}
            at={first()?.at ?? start()}
            style={isFar(start() ?? now(), now()) ? 'dateTime' : 'time'}
            role="codeSmall"
            tone="muted"
          />
          <Text role="small" tone="muted" weight={1} maxLines={1}>
            {start() === null
              ? `in the last ${isLive(props.place.window()) ? many((props.place.window() as { hours: number }).hours, 'hour') : 'hours'}`
              : first()
                ? countsText(s().bars().hour, s().at() as number)
                : ''}
          </Text>
        </Row>
      </Column>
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
    </Row>
  )
}

// ── The lines ───────────────────────────────────────────────────────────────

/** A murmur of so many lines or more fills its strip. */
const WIDE = 60
interface Shown {
  key: string
  kind: 0 | 1 | 2 | 3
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
  role: 'body' | 'strong'
  counts: number[]
  wide: number
  hues: Hue[]
}
const EMPTY: Omit<Shown, 'key' | 'kind'> = {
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
  role: 'body',
  counts: [],
  wide: WIDE,
  hues: [],
}
function shownOf(p: LogPlace, r: LogRow): Shown {
  if (r.kind === 'minute')
    return { ...EMPTY, key: r.key, kind: 0, at: r.at, style: isFar(r.at, now()) ? 'dateTime' : 'time' }
  if (r.kind === 'note') return { ...EMPTY, key: r.key, kind: 3, text: r.text, tone: r.tone }
  if (r.kind === 'murmur')
    return {
      ...EMPTY,
      key: r.key,
      kind: 2,
      text: murmurText(r),
      counts: r.each,
      hues: r.who.map(p.hueOf),
      wide: Math.max(WIDE, r.lines),
    }
  const l = r.line
  return {
    ...EMPTY,
    key: r.key,
    kind: 1,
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
    role: untrack(p.line)?.key === r.key ? 'strong' : 'body',
  }
}

export function Lines(props: { place: LogPlace; stream: Stream }) {
  const p = () => props.place
  const s = () => props.stream
  const f = () => s().feed
  const rows = createList<Shown>({ key: 'key', kind: 'kind' })
  const byKey = new Map<string, LogLine>()
  createEffect(() => {
    const lines = s().lines()
    const folded = !p().filter().search
    const made = rowsOf(lines, { folded, open: s().open(), holes: f().holes() })
    untrack(() => {
      byKey.clear()
      for (const r of made) if (r.kind === 'line') byKey.set(r.key, r.line)
      rows.set(made.map((r) => shownOf(p(), r)))
    })
  })
  createEffect((had: string | null) => {
    const key = p().line()?.key ?? null
    if (had !== key) {
      if (had) rows.update(had, { selected: false, role: 'body' })
      if (key) rows.update(key, { selected: true, role: 'strong' })
    }
    return key
  }, null)
  const desk = room() === 'desk'
  const pick = (item: Shown) => p().setLine(byKey.get(item.key) ?? null)
  const Many = (at: { row: Bound<Shown> }) => (
    <Button
      kind="ghost"
      small
      height={desk ? 22 : undefined}
      visible={at.row.many}
      a11yLabel="Show each of them"
      onPress={(item: Shown) => s().unfold(item.key)}
      text={at.row.times}
    />
  )
  const Rows = (at: { live: boolean }) => (
    <List
      testTag="lines"
      weight={1}
      source={rows}
      anchor={at.live && f().last() ? 'bottom' : 'top'}
      onStartReached={at.live ? () => f().older() : undefined}
      onEndReached={() => f().newer()}
      header={
        <Row gap={8} align="center" justify="center" padding={8} visible={!!rows.items().length}>
          <Show
            when={!f().first()}
            fallback={
              <Text role="small" tone="faint" testTag="the-first">
                Nothing older is kept
              </Text>
            }
          >
            <Button testTag="older" kind="ghost" small loading={f().busy() === 'older'} onPress={() => f().older()}>
              Earlier lines
            </Button>
          </Show>
        </Row>
      }
      empty={<NoLines place={p()} stream={s()} />}
      footer={
        <Column padding={[8, 16, 16, 16]} visible={!!rows.items().length && (!!f().error() || !f().live())}>
          <Show
            when={f().error()}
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
                <Button testTag="more" kind="outline" small onPress={() => f().newer()}>
                  Try again
                </Button>
              </Row>
            )}
          </Show>
        </Column>
      }
      templates={[
        (row: Bound<Shown>) => (
          <Row padding={[14, 16, 4, 16]}>
            <Timestamp at={row.at} style={row.style} role="codeSmall" tone="secondary" />
          </Row>
        ),
        (row: Bound<Shown>) =>
          desk ? (
            // The catalogue's row is as tall as a finger: a desk reads a log line by line.
            <Row gap={10} align="start" padding={[5, 16]}>
              <Text role="codeSmall" tone={row.mark} text={row.sec} width={50} />
              <Row gap={8} width={92} align="center">
                <StatusDot hue={row.hue} visible={row.named} />
                <Text role="smallStrong" maxLines={1} weight={1} visible={row.named} text={row.who} />
              </Row>
              <Text
                testTag="line-row"
                weight={1}
                maxLines={3}
                role={row.role}
                tone={row.tone}
                text={row.text}
                onPress={(item: Shown) => pick(item)}
                onLongPress={(item: Shown) => void lineMenu(p(), byKey.get(item.key))}
              />
              <Many row={row} />
              <Icon name="chevron-right" tone="muted" size={16} visible={row.selected} />
            </Row>
          ) : (
            <ListRow
              testTag="line-row"
              title={row.text}
              titleLines={3}
              tone={row.tone}
              hue={row.hue}
              selected={row.selected}
              onPress={(item: Shown) => pick(item)}
              onLongPress={(item: Shown) => void lineMenu(p(), byKey.get(item.key))}
              leading={
                <Column width={64}>
                  <Text role="codeSmall" tone={row.mark} text={row.sec} />
                  <Text role="codeSmall" tone="muted" maxLines={1} visible={row.named} text={row.who} />
                </Column>
              }
              trailing={<Many row={row} />}
            />
          ),
        (row: Bound<Shown>) => (
          <Row gap={10} align="center" padding={[2, 16, 2, desk ? 178 : 100]}>
            <Meter width={90} thickness={5} values={row.counts} hues={row.hues} max={row.wide} />
            <Text
              role="small"
              tone="muted"
              weight={1}
              maxLines={1}
              text={row.text}
              onPress={(item: Shown) => s().unfold(item.key)}
            />
          </Row>
        ),
        (row: Bound<Shown>) => (
          <Text role="small" tone={row.tone} text={row.text} padding={[6, 16, 6, desk ? 178 : 100]} />
        ),
      ]}
    />
  )
  // Each opening has a list of its own: it opens at its end in the present, and at its beginning at a moment.
  return (
    <Column weight={1}>
      <For each={[f().at()]}>{(at) => <Rows live={at.at === null} />}</For>
    </Column>
  )
}

/** Nothing at hand: it reads, it couldn't, or nothing was said. */
function NoLines(props: { place: LogPlace; stream: Stream }) {
  const f = () => props.stream.feed
  const say = () => nothingSaid(props.place)
  const narrowed = () => {
    const x = props.place.filter()
    return x.problems || x.worker !== null || !!x.search
  }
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
              !narrowed() && f().at().at !== null ? 'No line was written after this moment.' : say().description
            }
            actions={
              <Button
                testTag="all-lines"
                small
                visible={narrowed()}
                onPress={() => props.place.ask({ search: '', problems: false, worker: null })}
              >
                Show everything
              </Button>
            }
          />
        }
      >
        {(e) => (
          <EmptyState
            testTag="lines-failed"
            icon="scroll-text"
            title="Couldn’t read the log"
            description={`${why(e())}.`}
            actions={
              <Button testTag="lines-retry" small enabled={iii.env.online} onPress={() => f().again()}>
                Try again
              </Button>
            }
          />
        )}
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
  if (i === 0) await copy(l.body ? `${l.text}\n${l.body}` : l.text)
  if (i === 1) p.ask({ worker: l.who })
  if (i === 2 && s) p.quiet.hush(s.id)
}

// ── Under them ──────────────────────────────────────────────────────────────

/** Who speaks, how often; a tap leaves only that voice, another brings the rest back. */
export function Voices(props: { place: LogPlace; stream: Stream }) {
  const p = () => props.place
  const all = () => props.stream.facets()
  const one = () => p().filter().worker
  /** One that is asked for and said nothing is still there to be let go. */
  const voices = createMemo(() => {
    const had = all()?.voices ?? []
    return one() !== null && !had.some((v) => v.who === one()) ? [{ who: one() as string, count: 0 }, ...had] : had
  })
  return (
    <Scroll axis="horizontal" gap={8} testTag="voices" padding={[8, 16]}>
      <Row gap={8} align="center">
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

/** Whether it follows the present, how, and what waits below. */
export function LiveBar(props: { place: LogPlace; stream: Stream }) {
  const f = () => props.stream.feed
  // What was just written is on its way to the screen: only what stays below for a moment waits.
  const [waits, setWaits] = createSignal(false)
  createEffect(() => {
    if (!f().waiting()) return void setWaits(false)
    const soon = setTimeout(() => setWaits(true), 600)
    onCleanup(() => clearTimeout(soon))
  })
  const stopped = () => props.place.env().status === 'stopped'
  return (
    <Row gap={8} align="center" padding={[8, 16]} testTag="live-bar">
      <StatusDot tone="ok" visible={f().live() && !!f().how()} />
      <Text role="small" tone="muted" weight={1} maxLines={1} testTag="how">
        {stopped()
          ? 'It is stopped'
          : !f().live()
            ? 'It stands still'
            : f().how() === 'asked'
              ? 'Read every 5 seconds'
              : f().how() === 'stream'
                ? 'As it is written'
                : 'Connecting…'}
      </Text>
      <Text role="small" tone="muted" visible={props.stream.hushed() > 0} testTag="hushed">
        {`${grouped(props.stream.hushed())} quiet`}
      </Text>
      <Show
        when={f().live() && !(waits() && f().waiting())}
        fallback={
          <Button
            testTag="live"
            kind="primary"
            small
            icon="arrow-down"
            enabled={!stopped()}
            keys="l"
            onPress={() => props.stream.key('live')}
          >
            {f().waiting() ? many(f().waiting(), 'new line') : 'Live'}
          </Button>
        }
      >
        <Button testTag="pause" kind="outline" small icon="pause" keys="l" onPress={() => f().pause()}>
          Stand still
        </Button>
      </Show>
    </Row>
  )
}

/** A phone and a fold: the hours, the lines, who speaks. */
export function StreamColumn(props: { place: LogPlace; stream: Stream }) {
  return (
    <Column weight={1}>
      <Column gap={8} padding={[4, 16, 8, 16]}>
        <Hours place={props.place} stream={props.stream} />
        <Standing place={props.place} stream={props.stream} />
      </Column>
      <Divider />
      <Lines place={props.place} stream={props.stream} />
      <Divider />
      <Voices place={props.place} stream={props.stream} />
      <LiveBar place={props.place} stream={props.stream} />
    </Column>
  )
}
