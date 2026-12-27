/** What a queue shows of itself: its last minutes, when what gave up was sent, what waits for another try. */

import {
  type Accessor,
  Chart,
  Column,
  Countdown,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  iii,
  type JsonObject,
  type JsonValue,
  ListRow,
  onCleanup,
  Row,
  Sentence,
  Show,
  Text,
  Timeline,
} from '@iii-dev/native-ui'
import { type Letter, type Line, type Queue, readLetters, readLine } from './model/api'
import { readTogether, titleText } from './model/letters'
import { countedFrom, cutText, endsOf, paceOf, rateText, type Scale, scaleOf, sinceBase, waitOf } from './model/pace'
import { shortSentence } from './model/rules'
import { aboutText, clockTime, count, grouped, MINUTE, plural, spanText, whenText } from './model/time'
import {
  base,
  clock,
  deadCount,
  deadOf,
  FN,
  hueOfQueue,
  lettersOf,
  now,
  onDevice,
  onTheirWay,
  overview,
  useOnScreen,
} from './store'
import { inked, Section, SIDE } from './ui'

/** Five minutes of ten seconds each. */
const BARS = 30
/** While it counts for less than a minute, the bars keep a width. */
const FEW = 6

/**
 * What arrived up, what was done down, every ten seconds, from where the counting began. `moment` is the start of the
 * picked stretch; a burst past the scale is cut at the end of its side, amber, and said under the chart.
 */
export function PaceChart(props: {
  queue: Queue
  height: number
  width?: number
  /** One for several charts; its own when missing. */
  scale?: Scale
  legend?: boolean
  /** No words about a bar that is cut. */
  quiet?: boolean
  moment?: number | null
  onMoment?: (at: number | null) => void
  testTag?: string
}) {
  const r = () => props.queue.recent
  const pace = () => paceOf(props.queue)
  const scale = () => props.scale ?? scaleOf([props.queue])
  const ends = () => endsOf(props.queue, scale())
  /** What goes down takes the room it needs: a bar is as long in every chart of a scale, and their lines are level. */
  const tall = () => Math.round((props.height * (ends().up + ends().down)) / (Math.max(1, scale().up) + scale().down))
  const bars = () => Math.max(FEW, Math.min(BARS, r()?.done.length ?? 0))
  const side = (counts: readonly number[] | undefined): (number | null)[] => {
    const kept = (counts ?? []).slice(-BARS)
    return [...new Array<null>(bars() - kept.length).fill(null), ...kept]
  }
  /** The bars past the end of their side. */
  const amber = (counts: readonly (number | null)[], end: number, tone: 'muted' | null) =>
    counts.map((n) => ((n ?? 0) > end ? ('attention' as const) : tone))
  const up = () => side(r()?.arrived)
  const down = () => side(r()?.done)
  /** When the last stretch began. */
  const last = () => (r()?.until ?? 0) - (r()?.every ?? 0)
  const at = (i: number) => last() - (bars() - 1 - i) * (r()?.every ?? 0)
  const selected = () => {
    const moment = props.moment
    const every = r()?.every
    if (moment == null || !every) return null
    const i = bars() - 1 - Math.round((last() - moment) / every)
    return i >= 0 && i < bars() ? i : null
  }
  const legend = () => {
    const p = pace()
    if (!props.legend || !p) return undefined
    return [`arrive ${rateText(p.arrived, p.span)}`, `done ${rateText(p.done, p.span)}`]
  }
  const cut = () => (props.quiet ? null : cutText([props.queue], scale(), clock()))
  return (
    <>
      <Chart
        testTag={props.testTag ?? `pace-${props.queue.name}`}
        kind="bar"
        stack="opposed"
        height={tall()}
        width={props.width}
        // The host cuts what goes up at max; what goes down it draws whole.
        series={[up(), down().map((n) => (n === null ? null : Math.min(n, ends().down)))]}
        hues={['none', hueOfQueue(props.queue.name)]}
        tones={[amber(up(), ends().up, 'muted'), amber(down(), ends().down, null)]}
        max={ends().up}
        zeros
        live={r() ? { at: onDevice(last()), every: r()?.every ?? 0 } : undefined}
        selected={selected()}
        legend={legend()}
        onSelect={props.onMoment ? (i) => props.onMoment?.(i === selected() || i >= bars() ? null : at(i)) : undefined}
      />
      <Show when={cut()}>
        {(said) => (
          <Text role="small" tone="muted" testTag="cut">
            {`The amber bar is cut short: ${said()}.`}
          </Text>
        )}
      </Show>
    </>
  )
}

/** `14:23:00, 5 arrived, 5 done`: the picked stretch in words. */
export function momentText(q: Queue, moment: number): string | null {
  const r = q.recent
  if (!r) return null
  const i = r.done.length - 1 - Math.round((r.until - r.every - moment) / r.every)
  if (i < 0 || i >= r.done.length) return null
  return `${clockTime(clock(), moment, true)}, ${grouped(r.arrived[i] ?? 0)} arrived, ${grouped(r.done[i])} done`
}

/** The last minutes with what one sent now has to wait. */
export function LastMinutes(props: { queue: Queue }) {
  const [moment, setMoment] = createSignal<number | null>(null)
  const pace = () => paceOf(props.queue)
  const aside = () => {
    const at = moment()
    const said = at === null ? null : momentText(props.queue, at)
    return said ?? `${clockTime(clock(), countedFrom(props.queue))} to now`
  }
  const wait = () => waitOf(props.queue)
  return (
    <Show when={pace()}>
      {(p) => (
        <Section title={`LAST ${spanText(p().span).toUpperCase()}`} aside={aside()} testTag="last-minutes">
          <Show
            when={p().arrived + p().done > 0}
            fallback={
              <Text tone="muted" testTag="quiet">
                Nothing came, and nothing was done.
              </Text>
            }
          >
            <PaceChart queue={props.queue} height={150} legend moment={moment()} onMoment={setMoment} />
          </Show>
          <Show when={wait() !== null && (wait() as number) >= MINUTE}>
            <Divider />
            <Row gap={12} align="center" padding={[4, 0]} testTag="wait-now">
              <Icon name="hourglass" size={18} tone="muted" />
              <Sentence
                role="body"
                weight={1}
                parts={inked(`One sent now is handled in *${aboutText(wait() ?? 0)}*`)}
              />
            </Row>
          </Show>
        </Section>
      )}
    </Show>
  )
}

/** When what gave up was sent: one bad stretch, or all along. */
export function WhenSent(props: {
  queue: Queue
  title?: string
  /** The line alone. */
  bare?: boolean
  /** No words under the line: they are said beside it. */
  silent?: boolean
}) {
  const sent = () => lettersOf(props.queue.name).flatMap((l) => (l.sentAt ? [l.sentAt] : []))
  const span = createMemo(() => {
    const all = sent()
    if (all.length < 2) return null
    const [first, last] = [Math.min(...all), Math.max(...all)]
    // From the last visit when it was before the first of them, else a little before it.
    const visit = base()?.at ?? Number.POSITIVE_INFINITY
    const since = visit < first && first - visit < 4 * (now() - first)
    const from = since ? visit : first - Math.max(MINUTE, (now() - first) / 8)
    // A little past now: its line is drawn only inside.
    return { from, since, first, last, to: now() + (now() - from) / 100 }
  })
  const since = () => sinceBase(props.queue, base())
  const words = () => {
    const s = span()
    if (!s) return ''
    const long = s.last - s.first
    const stretch = long < 2 * MINUTE ? 'All were sent within two minutes' : `They were sent over ${spanText(long)}`
    const last = `the last one at ${whenText(clock(), s.last, now())}`
    const done = since()
    const b = base()
    const handled =
      done && b && done.done > 0
        ? ` Since ${whenText(clock(), b.at, now())}, ${grouped(done.done)} ${plural(done.done, 'was', 'were')} handled.`
        : ''
    return `${stretch}, ${last}.${handled}`
  }
  const share = () => {
    const s = since()
    const dead = deadCount(props.queue)
    return s && dead && s.gaveUp >= dead && s.done > 0 ? `1 in ${grouped((s.done + s.gaveUp) / s.gaveUp)}` : null
  }
  return (
    <Show when={span()}>
      {(s) => (
        <Show when={!props.bare} fallback={<SentLine span={s()} sent={sent()} />}>
          <Section title={props.title ?? 'GAVE UP, BY WHEN THEY WERE SENT'} aside={share()} testTag="when-sent">
            <SentLine span={s()} sent={sent()} />
            <Text tone="secondary" visible={!props.silent} testTag="when-sent-text">
              {words()}
            </Text>
          </Section>
        </Show>
      )}
    </Show>
  )
}

interface Span {
  from: number
  /** `from` is the last visit, and worth its time under the line. */
  since: boolean
  first: number
  last: number
  to: number
}

function SentLine(props: { span: Span; sent: readonly number[] }) {
  const s = () => props.span
  return (
    <Column gap={4}>
      <Timeline
        testTag="when-sent-line"
        dense
        now
        labelWidth={0}
        height={32}
        nowLabel="now"
        from={onDevice(s().from)}
        to={onDevice(s().to)}
        tracks={[
          {
            id: 'dead',
            label: 'Gave up',
            marks: props.sent.map((at) => ({ at: onDevice(at), state: 'failed' as const })),
          },
        ]}
        highlights={[
          { at: onDevice(s().first), for: s().last - s().first, tone: 'warning', label: 'When they were sent' },
        ]}
      />
      <Axis span={s()} />
    </Column>
  )
}

/** The times under a dense Timeline, each where it is; one that would not fit is left out. */
function Axis(props: { span: Span }) {
  const cells = () => {
    const { from, since, first, last, to } = props.span
    const all = to - from
    const cuts = [{ at: from, said: since }]
    // About 50 dp of a phone's width for a time.
    for (const at of [first, last]) {
      const before = cuts[cuts.length - 1]
      if ((!before.said || at - before.at >= all * 0.15) && to - at >= all * 0.12) cuts.push({ at, said: true })
    }
    return cuts.map((cut, i) => ({ ...cut, weight: ((cuts[i + 1]?.at ?? to) - cut.at) / all }))
  }
  return (
    <Row>
      <For each={cells()}>
        {(cell, i) => (
          <Row weight={cell.weight}>
            <Text role="codeSmall" tone="muted" maxLines={1} overflow="clip">
              {cell.said ? clockTime(clock(), cell.at) : ''}
            </Text>
            <Text role="codeSmall" weight={1} align="end" maxLines={1} visible={i() === cells().length - 1}>
              now
            </Text>
          </Row>
        )}
      </For>
    </Row>
  )
}

/** So many of the ones that wait for another try are named. */
const NAMED = 5

/**
 * What waits in a queue, read again with every overview while it is on
 * screen. What the named ones hold is asked for once: the engine keeps every
 * answer in its traces.
 */
export function useLine(queue: Accessor<Queue | undefined>): Accessor<Line | null> {
  const [line, setLine] = createSignal<Line | null>(null)
  const onScreen = useOnScreen()
  let held = new Map<string, JsonValue | undefined>()
  const read = async (q: Queue): Promise<Line> => {
    const ask = async (more: JsonObject) =>
      readLine(await iii.call(FN.waiting, { queue: q.name, ...more }, { timeoutMs: 10_000 }), q)
    const now = await ask({ limit: 2 * NAMED })
    const again = now.messages.filter((m) => m.tries > 0).slice(0, NAMED)
    const unread = again.filter((m) => !held.has(m.id)).map((m) => m.id)
    const more = unread.length ? (await ask({ message_ids: unread, payloads: true, shorten: true })).messages : []
    held = new Map([
      ...again.flatMap((m) => (held.has(m.id) ? [[m.id, held.get(m.id)] as const] : [])),
      ...more.map((m) => [m.id, m.data] as const),
    ])
    return { ...now, messages: now.messages.map((m) => ({ ...m, data: held.get(m.id) })) }
  }
  createEffect(() => {
    const o = overview()
    const q = queue()
    if (!o?.can.waiting || !q || !onScreen()) return
    if (!q.waiting) return setLine(null)
    let mine = true
    onCleanup(() => {
      mine = false
    })
    read(q).then(
      (now) => mine && setLine(now),
      // The rest of the page says what it knows without it.
      () => mine && setLine(null),
    )
  })
  return line
}

/** A message as an example of the others. */
export type Example = Pick<Letter, 'data' | 'cut'>

/**
 * What a message of a topic looks like: the last one that gave up, else the first that waits. Asked for once. One
 * that is all here goes before one that is too long.
 */
export function useExample(
  queue: Accessor<Queue | undefined>,
  wanted: Accessor<boolean>,
): Accessor<Example | undefined> {
  const [found, setFound] = createSignal<Example | undefined>(undefined)
  const onScreen = useOnScreen()
  let asking = false
  const ask = async (q: Queue): Promise<Example | undefined> => {
    if (q.dead) {
      const its = { topic: q.name, offset: q.dead - 1, limit: 1, shorten: true }
      const [last] = readLetters(await iii.call(FN.dead, its, { timeoutMs: 10_000 }), q)
      if (last) return last
    }
    if (!q.waiting || !overview()?.can.waiting) return undefined
    const its = { queue: q.name, limit: 1, payloads: true, shorten: true }
    const [first] = readLine(await iii.call(FN.waiting, its, { timeoutMs: 10_000 }), q).messages
    return first?.data === undefined ? undefined : { data: first.data, cut: first.cut }
  }
  createEffect(() => {
    const q = queue()
    if (!q || !wanted() || !onScreen() || found() !== undefined) return
    const dead = deadOf(q.name)
    const letters = lettersOf(q.name)
    if (dead?.whole && letters.length) {
      const all = [...letters].reverse()
      return void setFound(() => all.find((l) => !l.cut.length) ?? all[0])
    }
    if (asking || (!q.dead && !q.waiting) || (q.dead && onTheirWay(q.name))) return
    asking = true
    ask(q)
      .then((one) => one && setFound(() => one))
      .catch(() => undefined)
      .finally(() => {
        asking = false
      })
  })
  return found
}

/** The ones that failed and wait for their next try, the soonest first. */
export function Retrying(props: { queue: Queue; line: Line | null }) {
  const all = () => props.line?.messages.filter((m) => m.tries > 0).slice(0, NAMED) ?? []
  /** Read as what gave up is, for their names. */
  const names = createMemo(() => {
    const letters = all().map(
      (m): Letter => ({
        id: m.id,
        data: m.data ?? null,
        cut: m.cut,
        calls: null,
        traceId: null,
        waitMs: null,
        attempts: m.tries,
        sentAt: m.sentAt,
        failedAt: null,
        tries: [],
        error: null,
        bytes: 0,
      }),
    )
    const reading = readTogether(letters)
    return letters.map((l) => titleText(l, reading))
  })
  const total = () => props.queue.rules?.tries
  return (
    <Show when={all().length}>
      <Section
        title="WAITING FOR THEIR NEXT TRY"
        aside={count(props.line?.retrying ?? 0, 'message')}
        testTag="retrying"
        rows
      >
        <Column>
          <For each={all()}>
            {(m, i) => (
              <>
                <ListRow
                  testTag={`retry-${m.id}`}
                  title={names()[i()]}
                  subtitle={`try ${m.tries + 1}${total() ? ` of ${total()}` : ''}, sent at ${whenText(clock(), m.sentAt, now())}`}
                  trailing={<Countdown until={onDevice(m.nextAt)} role="code" tone="muted" />}
                />
                <Divider />
              </>
            )}
          </For>
        </Column>
      </Section>
    </Show>
  )
}

/** The rules of a named queue in a line that opens them, or where a topic's are. */
export function RulesRow(props: { queue: Queue }) {
  return (
    <Section title="RULES" testTag="rules" rows>
      <Show
        when={props.queue.rules}
        fallback={
          <Text role="small" tone="muted" padding={[0, SIDE]} testTag="no-rules">
            They are in the code of whoever listens to this topic: how often it is tried and how long it waits.
          </Text>
        }
      >
        {(rules) => (
          <ListRow
            testTag="rules-row"
            title={shortSentence(rules())
              .map((p) => (typeof p === 'string' ? p : p.text))
              .join(' ')
              .replace(/ ,/g, ',')}
            chevron
            onPress={() => void iii.nav.push('rules', { queue: props.queue.name })}
          />
        )}
      </Show>
    </Section>
  )
}
