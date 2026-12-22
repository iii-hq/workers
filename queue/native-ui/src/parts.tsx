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
  ListRow,
  onCleanup,
  Row,
  Sentence,
  Show,
  Text,
  Timeline,
} from '@iii-dev/native-ui'
import { type Letter, type Line, type Queue, readLine } from './model/api'
import { readTogether, titleText } from './model/letters'
import { paceOf, rateText, sinceBase, waitOf } from './model/pace'
import { shortSentence } from './model/rules'
import { aboutText, clockTime, count, grouped, MINUTE, plural, spanText, whenText } from './model/time'
import { base, clock, deadCount, FN, hueOfQueue, lettersOf, now, overview, useOnScreen } from './store'
import { inked, Section } from './ui'

/** Bars of ten seconds: five minutes of them, also while the worker has fewer. */
const BARS = 30

const padded = (counts: readonly number[]): (number | null)[] => [
  ...new Array<null>(Math.max(0, BARS - counts.length)).fill(null),
  ...counts.slice(-BARS),
]

/** What arrived up, what was done down, every ten seconds. `moment` is the start of the picked stretch. */
export function PaceChart(props: {
  queue: Queue
  height: number
  width?: number
  max?: number
  legend?: boolean
  moment?: number | null
  onMoment?: (at: number | null) => void
  testTag?: string
}) {
  const r = () => props.queue.recent
  const pace = () => paceOf(props.queue)
  /** When the last stretch began. */
  const last = () => (r()?.until ?? 0) - (r()?.every ?? 0)
  const at = (i: number) => last() - (BARS - 1 - i) * (r()?.every ?? 0)
  const selected = () => {
    const moment = props.moment
    const every = r()?.every
    if (moment == null || !every) return null
    const i = BARS - 1 - Math.round((last() - moment) / every)
    return i >= 0 && i < BARS ? i : null
  }
  const legend = () => {
    const p = pace()
    if (!props.legend || !p) return undefined
    return [`arrive ${rateText(p.arrived, p.span)}`, `done ${rateText(p.done, p.span)}`]
  }
  return (
    <Chart
      testTag={props.testTag ?? `pace-${props.queue.name}`}
      kind="bar"
      stack="opposed"
      height={props.height}
      width={props.width}
      series={[padded(r()?.arrived ?? []), padded(r()?.done ?? [])]}
      hues={['none', hueOfQueue(props.queue.name)]}
      tones={['muted', null]}
      max={props.max}
      live={r() ? { at: last(), every: r()?.every ?? 0 } : undefined}
      selected={selected()}
      legend={legend()}
      onSelect={props.onMoment ? (i) => props.onMoment?.(i === selected() || i >= BARS ? null : at(i)) : undefined}
    />
  )
}

/** `14:23:00, 5 arrived, 5 done`: the picked stretch in words. */
export function momentText(q: Queue, moment: number): string | null {
  const r = q.recent
  if (!r) return null
  const i = r.done.length - 1 - Math.round((r.until - r.every - moment) / r.every)
  if (i < 0 || i >= r.done.length) return null
  return `${clockTime(clock(), moment, true)}, ${r.arrived[i] ?? 0} arrived, ${r.done[i]} done`
}

/** The last minutes with what one sent now has to wait. */
export function LastMinutes(props: { queue: Queue }) {
  const [moment, setMoment] = createSignal<number | null>(null)
  const pace = () => paceOf(props.queue)
  const aside = () => {
    const at = moment()
    const said = at === null ? null : momentText(props.queue, at)
    const from = (props.queue.recent?.until ?? 0) - (pace()?.span ?? 0)
    return said ?? `${clockTime(clock(), from)} to now`
  }
  const wait = () => waitOf(props.queue)
  return (
    <Show when={pace()}>
      {(p) => (
        <Section title={`LAST ${spanText(p().span).toUpperCase()}`} aside={aside()} testTag="last-minutes">
          <PaceChart queue={props.queue} height={150} legend moment={moment()} onMoment={setMoment} />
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
export function WhenSent(props: { queue: Queue; title?: string; bare?: boolean }) {
  const sent = () => lettersOf(props.queue.name).flatMap((l) => (l.sentAt ? [l.sentAt] : []))
  const span = createMemo(() => {
    const all = sent()
    if (all.length < 2) return null
    const [first, last] = [Math.min(...all), Math.max(...all)]
    // From the last visit when it was before the first of them, else a little before it.
    const visit = base()?.at ?? Number.POSITIVE_INFINITY
    const from =
      visit < first && first - visit < 4 * (now() - first) ? visit : first - Math.max(MINUTE, (now() - first) / 8)
    // A little past now: its line is drawn only inside.
    return { from, first, last, to: now() + (now() - from) / 100 }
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
            <Text tone="secondary" testTag="when-sent-text">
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
        from={s().from}
        to={s().to}
        tracks={[{ id: 'dead', label: 'Gave up', marks: props.sent.map((at) => ({ at, state: 'failed' as const })) }]}
        highlights={[{ at: s().first, for: s().last - s().first, tone: 'warning', label: 'When they were sent' }]}
      />
      <Axis from={s().from} first={s().first} last={s().last} to={s().to} />
    </Column>
  )
}

/** The times under a dense Timeline, each where it is; one that would not fit is left out. */
function Axis(props: { from: number; first: number; last: number; to: number }) {
  const all = () => props.to - props.from
  const cells = () => {
    const cuts = [props.from]
    // About 50 dp of a phone's width for a time.
    for (const at of [props.first, props.last]) {
      if (at - cuts[cuts.length - 1] >= all() * 0.15 && props.to - at >= all() * 0.12) cuts.push(at)
    }
    return cuts.map((at, i) => ({ at, weight: ((cuts[i + 1] ?? props.to) - at) / all() }))
  }
  return (
    <Row>
      <For each={cells()}>
        {(cell, i) => (
          <Row weight={cell.weight}>
            <Text role="codeSmall" tone="muted" maxLines={1} overflow="clip">
              {clockTime(clock(), cell.at)}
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

/** What waits in a queue, read again with every overview while it is on screen. */
export function useLine(queue: Accessor<Queue | undefined>, limit = 20): Accessor<Line | null> {
  const [line, setLine] = createSignal<Line | null>(null)
  const onScreen = useOnScreen()
  createEffect(() => {
    const o = overview()
    const q = queue()
    if (!o?.can.waiting || !q || !onScreen()) return
    if (!q.waiting) return setLine(null)
    let mine = true
    onCleanup(() => {
      mine = false
    })
    iii.call(FN.waiting, { queue: q.name, limit, payloads: true }, { timeoutMs: 10_000 }).then(
      (raw) => mine && setLine(readLine(raw)),
      // The rest of the page says what it knows without it.
      () => mine && setLine(null),
    )
  })
  return line
}

/** The ones that failed and wait for their next try, the soonest first. */
export function Retrying(props: { queue: Queue; line: Line | null }) {
  const SHOWN = 5
  const all = () => props.line?.messages.filter((m) => m.tries > 0) ?? []
  /** Read as what gave up is, for their names. */
  const names = createMemo(() => {
    const letters = all().map(
      (m): Letter => ({
        id: m.id,
        data: m.data ?? null,
        calls: null,
        traceId: null,
        waitMs: null,
        attempts: m.tries,
        sentAt: m.sentAt,
        failedAt: null,
        tries: [],
        error: null,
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
      >
        <Column>
          <For each={all().slice(0, SHOWN)}>
            {(m, i) => (
              <ListRow
                testTag={`retry-${m.id}`}
                title={names()[i()]}
                subtitle={`try ${m.tries + 1}${total() ? ` of ${total()}` : ''}, sent at ${whenText(clock(), m.sentAt, now())}`}
                trailing={<Countdown until={m.nextAt} role="code" tone="muted" />}
              />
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
    <Section title="RULES" testTag="rules">
      <Show
        when={props.queue.rules}
        fallback={
          <Text role="small" tone="muted" testTag="no-rules">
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
