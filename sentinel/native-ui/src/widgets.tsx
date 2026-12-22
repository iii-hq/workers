/**
 * What sentinel puts on Home: how many problems need a person, one of them,
 * the next thing to do, an agent at work, the day, what is silenced and what
 * was found. They read what the pages read (one VM, one store), and nothing
 * in them ticks: the host moves the clocks.
 */

import {
  type Accessor,
  Button,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  defineWidget,
  For,
  HeatGrid,
  iii,
  type JSX,
  ListRow,
  Progress,
  param,
  Row,
  Show,
  Spinner,
  StatusDot,
  Text,
  Timeline,
  type TimelineTrack,
  Timestamp,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { close, findOutFromHome, openProblem, silence, undo } from './actions'
import { type Details, readDetails } from './model/api'
import { heatOf, hoursOf } from './model/hours'
import { LANES, laneCards, lanesHero, lanesOf, windowOf } from './model/lanes'
import {
  asksYou,
  type Card,
  gaveNothing,
  isFound,
  isLooking,
  isOpen,
  near,
  quietSince,
  silence as silenceOf,
} from './model/problems'
import { count, grouped, midnight } from './model/time'
import {
  errorsText,
  firstSentence,
  isBehind,
  labelOf,
  lookedText,
  missingText,
  problemHero,
  SURE,
  sinceText,
  upper,
  workerOf,
} from './model/words'
import { sinceBars } from './pages/look'
import { quietFrom, stoppedAt } from './pages/quiet'
import { barsOf, silencedKnown, silencedMany, useLastDay } from './pages/today'
import {
  card,
  cardFor,
  cards,
  clock,
  type Done,
  day,
  dayKnown,
  done,
  FN,
  gap,
  health,
  here,
  hero,
  hoursError,
  hueOf,
  isActing,
  loadError,
  looks,
  month,
  monthKnown,
  now,
  reading,
  sameClock,
  useOf,
  useSentinel,
  view,
  watch,
} from './store'
import { Many, silentCount, useHeld, usePlaces, useSteady } from './ui'

/** What the problem parameter is when none was picked: whichever needs a person first. */
const ANY = 'any'
const params = { problem: param.from('sentinel::groups::options', { label: 'Problem', default: ANY }) }

/** The widget's view once there is something to draw; before that, why not. */
function Ready(props: { children: JSX.Element }) {
  return (
    <Show
      when={reading()}
      fallback={
        <Column weight={1} justify="center" align="center">
          <Show when={loadError()} fallback={<Spinner />}>
            <Text testTag="widget-error" role="small" tone="muted" align="center" maxLines={4}>
              {loadError()}
            </Text>
          </Show>
        </Column>
      }
    >
      {props.children}
    </Show>
  )
}

const Nothing = (props: { text: string }) => (
  <Column weight={1} justify="center">
    <Text testTag="widget-empty" tone="muted" align="center" maxLines={4}>
      {props.text}
    </Text>
  </Column>
)

/** The hours could not be read: that is not the same as none. */
const NoHours = () => <Nothing text={`The hours are missing: ${hoursError()}`} />

/** `still going`, `came back`: where one stands, in the badge's few words. */
const standing = (c: Card): string => labelOf(c, clock(), now()).word.toLowerCase()
const toneOf = (c: Card | null | undefined) => (c?.going ? 'danger' : c?.back ? 'warning' : 'default')

/** Nothing needs a person: for how long, while that is known. */
function QuietFor(props: { small?: boolean }) {
  const last = createMemo(() => quietSince(cards()))
  const from = () => quietFrom(last())
  const on = () => watch().on
  const missing = () => {
    const h = health()
    return h ? missingText(isBehind(h) ? h : { ...h, waiting: 0 }, clock(), now()) : []
  }
  return (
    <Column weight={1} gap={2} testTag="widget-quiet">
      <Show
        when={!view().restless.length && from()}
        fallback={
          <Column weight={1} gap={2}>
            <Text testTag="widget-calm" maxLines={2}>
              {on() === false ? 'What fails now is not read' : hero().title}
            </Text>
            <Text role="small" tone="secondary" maxLines={2} visible={on() !== false && view().restless.length > 0}>
              {hero().line}
            </Text>
          </Column>
        }
      >
        {(since: Accessor<number>) => (
          <Column weight={1}>
            <Text role="small" tone="muted">
              Quiet for
            </Text>
            <Timestamp
              at={here(since())}
              style="elapsed"
              role={props.small ? 'title' : 'display'}
              size={props.small ? 32 : 44}
            />
          </Column>
        )}
      </Show>
      <Row gap={8} align="center" visible={on() !== null}>
        <StatusDot tone={on() && !missing().length ? 'ok' : 'warn'} />
        <Text role="small" maxLines={2}>
          {stoppedAt()
            ? `Not reading since ${stoppedAt()}`
            : on()
              ? ['Watching', ...missing()].join(', ')
              : 'Not watching'}
        </Text>
      </Row>
    </Column>
  )
}

// ── Need you ────────────────────────────────────────────────────────────────

/** A row of the large one with its buttons, and the line under them. */
const NEED = 108
const FOOT = 40

export const need = defineWidget({
  title: 'Need you',
  icon: 'radar',
  blurb: 'How many problems need you now, and what to do about each',
  sizes: ['S', 'L'],
  size: 'S',
  view: NeedView,
})

function NeedView() {
  const w = useWidget<typeof need>()
  useSentinel()
  const n = () => view().needs.length
  /** `200+`: of the ones it did not read, how many need a person is not known. */
  const said = () => `${n()}${reading()?.more ? '+' : ''}`
  const parts = () => {
    const all = view().needs
    const going = all.filter((c) => c.going).length
    const back = all.filter((c) => c.back && !c.going).length
    const rest = all.length - going - back
    return [
      ...(going ? [{ text: `${going} still going`, tone: 'danger' as const }] : []),
      ...(back ? [{ text: `${back} came back`, tone: 'warning' as const }] : []),
      ...(rest ? [{ text: `${rest} to look at`, tone: 'secondary' as const }] : []),
    ].slice(0, 2)
  }
  return (
    <Widget testTag="need" badge={w.size() === 'L' && n() ? said() : null}>
      <Ready>
        <Show
          when={n() || (w.size() === 'L' && done().length)}
          fallback={
            <Show when={view().looking.length} fallback={<QuietFor small={w.size() === 'S'} />}>
              <Nothing text={hero().line} />
            </Show>
          }
        >
          <Show when={w.size() === 'L'} fallback={<Count n={said()} parts={parts()} />}>
            <Needs room={Math.max(1, Math.floor((w.box().h - FOOT) / NEED))} />
          </Show>
        </Show>
      </Ready>
    </Widget>
  )
}

/** The figure of the small one, larger than any words. */
const FIGURE = 48

function Count(props: { n: string; parts: { text: string; tone: 'danger' | 'warning' | 'secondary' }[] }) {
  return (
    <Column weight={1}>
      <Text role="display" size={FIGURE} weight={1} testTag="need-count">
        {props.n}
      </Text>
      <For each={props.parts}>
        {(p) => (
          <Text role="small" tone={p.tone} maxLines={1}>
            {p.text}
          </Text>
        )}
      </For>
    </Column>
  )
}

interface NeedOf {
  c: Card
  taken: Done | null
}

function Needs(props: { room: number }) {
  /** Those that wait, and in their place those just decided on, to take back. */
  const rows = (): NeedOf[] => [
    ...view().needs.map((c) => ({ c, taken: null })),
    ...done().flatMap((x) => {
      const c = card(x.id)
      return c ? [{ c, taken: x }] : []
    }),
  ]
  const byId = createMemo(() => new Map(rows().map((r) => [r.c.problem.id, r])))
  const places = usePlaces(
    () => [...byId().keys()],
    () => props.room,
  )
  const drawn = () =>
    places()
      .slice(0, props.room)
      .map((id) => byId().get(id) as NeedOf)
  const foot = () => {
    const rest = places()
      .slice(props.room)
      .flatMap((id) => (byId().get(id)?.taken ? [] : (byId().get(id)?.c ?? [])))
    const [more, going] = [rest.length, rest.filter((c) => c.going).length]
    if (more === 1) return `1 more needs you${going ? ', still going' : ''}`
    if (more) return `${more} more need you${going ? `, ${going} still going` : ''}`
    const kin = view().with.reduce((n, g) => n + g.rows.length, 0)
    const none = view().also.filter(gaveNothing).length
    const said = [
      ...(kin
        ? [`${kin} more came with ${view().with.length === 1 ? view().with[0].head.problem.title : 'them'}`]
        : []),
      ...(none ? [`${none} ${none === 1 ? 'is' : 'are'} open with no cause`] : []),
    ]
    return said.join(', ')
  }
  return (
    <Column weight={1}>
      <Column weight={1}>
        <Many of={drawn()} id={(r) => r.c.problem.id} testTag="need">
          {(r) => (
            <Column gap={6} padding={[0, 0, 8, 0]}>
              <NeedRow card={r().c} said={r().taken?.said ?? null} ids={r().taken?.ids ?? null} />
              <Divider />
            </Column>
          )}
        </Many>
      </Column>
      <Text testTag="need-foot" role="small" tone="muted" maxLines={2} visible={!!foot()}>
        {foot()}
      </Text>
    </Column>
  )
}

function NeedRow(props: { card: Card; said: string | null; ids: readonly string[] | null }) {
  const p = () => props.card.problem
  const busy = () => isActing(p().id)
  const kin = () =>
    view()
      .with.find((w) => w.head.problem.id === p().id)
      ?.rows.map((c) => c.problem) ?? []
  const second = () =>
    props.ids
      ? { text: 'Undo', run: () => undo(props.ids ?? []) }
      : props.card.found
        ? { text: 'Solved', run: () => close(p(), false, kin()) }
        : { text: 'Silence', run: () => silence(p(), { kind: 'occurrences', count: 50 }) }
  return (
    <>
      <ListRow
        testTag={`need-row:${p().id}`}
        time={props.card.stretch.since}
        timeTone="muted"
        zone={clock().timezone}
        hue={hueOf(p().worker)}
        title={p().title}
        subtitle={props.said ?? `${workerOf(props.card)} · ${standing(props.card)}, ${errorsText(props.card)}`}
        onPress={() => openProblem(p().id)}
      />
      <Row gap={8}>
        <Show when={!props.said}>
          <Button
            testTag={`need-go:${p().id}`}
            kind="outline"
            small
            weight={1}
            loading={busy()}
            enabled={props.card.found || iii.env.online}
            onPress={() => (props.card.found ? openProblem(p().id) : void findOutFromHome(p(), true))}
          >
            {props.card.found ? (p().brief?.hasFix ? 'See why and fix it' : 'See why') : 'Find out why'}
          </Button>
        </Show>
        <Button
          testTag={`need-act:${p().id}`}
          kind="outline"
          small
          weight={props.said ? 1 : undefined}
          enabled={iii.env.online && !busy()}
          onPress={() => void second().run()}
        >
          {second().text}
        </Button>
      </Row>
    </>
  )
}

// ── One problem ─────────────────────────────────────────────────────────────

export const problem = defineWidget({
  title: 'One problem',
  icon: 'radar',
  blurb: 'One problem: how often it comes, and when it came last',
  sizes: ['S', 'M', 'L'],
  size: 'S',
  params,
  view: ProblemView,
})

/** The one picked, else the first that needs a person, else the last that failed. */
const theOne = (id: string): Card | null =>
  id !== ANY
    ? (card(id) ?? null)
    : (view().needs[0] ?? view().looking[0] ?? view().also[0] ?? quietSince(cards()) ?? null)

function ProblemView() {
  const w = useWidget<typeof problem>()
  useSentinel()
  const id = () => w.params().problem || ANY
  /** One the list left out is read by itself: closed long ago, or past the most the worker answers. */
  const alone = useOf(
    id,
    FN.get,
    () => (id() !== ANY && reading() && !card(id()) ? { group_id: id() } : null),
    readDetails,
  )
  const it = createMemo(() => theOne(id()) ?? (alone.value() ? cardFor((alone.value() as Details).problem) : null))
  const none = () => {
    if (id() === ANY) return 'No problem is known yet'
    return alone.gone() ? 'This problem is not kept any more' : alone.error() || 'Reading it'
  }
  const heat = createMemo(() => {
    const c = it()
    // The month to the hour: what a heat map needs.
    return (
      c &&
      heatOf(hoursOf(month(), c.problem.id), clock(), now(), {
        going: c.going,
        stopped: c.stopped && isOpen(c.problem),
        first: c.problem.first,
        from: monthKnown(c),
      })
    )
  })
  return (
    <Widget
      testTag="problem"
      badge={it() && w.size() !== 'S' ? standing(it() as Card) : null}
      // The tone is the badge's; a small one has none, and red all over says too much.
      tone={w.size() !== 'S' && it() && isOpen((it() as Card).problem) ? toneOf(it()) : 'default'}
      open={it() ? 'problem' : 'root'}
      openParams={it() ? { id: it()?.problem.id ?? '' } : {}}
    >
      <Ready>
        <Show when={it()} fallback={<Nothing text={none()} />}>
          {(c: Accessor<Card>) => (
            <Show
              // One that began today has no other day to compare with: its bars say more.
              when={w.size() === 'L' && (heat()?.rows.length ?? 0) > 1}
              fallback={<Small card={c()} size={w.size()} />}
            >
              <Column weight={1} gap={8}>
                <Column>
                  <Text role="strong" maxLines={1}>
                    {c().problem.title}
                  </Text>
                  <Text role="small" tone="secondary" maxLines={1}>
                    {`${c().today ? `${count(c().today, 'error')} today` : dayKnown(c()) <= midnight(clock(), now()) ? 'None today' : 'None known today'}, ${grouped(c().problem.count)} since ${sinceText(clock(), c().problem.first, now()).replace(/ \d\d:\d\d.*$/, '')}`}
                  </Text>
                </Column>
                <Column weight={1}>
                  <HeatGrid
                    testTag="problem-heat"
                    rows={heat()?.rows.slice(-rowsIn(w.box().h)) ?? []}
                    columns={heat()?.columns ?? []}
                    cells={lastRows(heat()?.cells ?? [], (heat()?.rows.length ?? 0) - rowsIn(w.box().h))}
                    hue={hueOf(c().problem.worker)}
                  />
                </Column>
                <Text role="small" maxLines={2} testTag="problem-says">
                  {heat()?.tell(...(heat()?.latest ?? [0, 0])).text ?? ''}
                </Text>
              </Column>
            </Show>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

/** The days a heat map has room for: 31 dp each, under the hours, over two lines of words. */
const rowsIn = (h: number) => Math.max(1, Math.floor((h - 44 - 24 - 48) / 31))
/** The cells of the last rows, once `cut` rows were left out. */
const lastRows = <T extends { r: number }>(cells: readonly T[], cut: number): T[] =>
  cut > 0 ? cells.filter((c) => c.r >= cut).map((c) => ({ ...c, r: c.r - cut })) : [...cells]

function Small(props: { card: Card; size: string }) {
  const c = () => props.card
  const bars = createMemo(() =>
    sinceBars(c(), hoursOf(day(), c().problem.id), now(), dayKnown(c()), props.size === 'S' ? 18 : 24),
  )
  const some = () => bars().some((b) => b.n)
  return (
    <Column weight={1} gap={6}>
      <Text role="strong" maxLines={props.size === 'M' ? 1 : 2}>
        {c().problem.title}
      </Text>
      <Column weight={1} justify="end">
        <Show when={some()}>
          <Chart
            testTag="problem-bars"
            kind="bar"
            height={{ S: 28, M: 44, L: 160 }[props.size] ?? 28}
            min={0}
            zeros
            series={barsOf(bars())}
            tones={bars().map((b) => (b.n ? (c().going ? 'danger' : c().back ? 'warning' : 'secondary') : 'faint'))}
          />
        </Show>
      </Column>
      <Row gap={4}>
        <Text role="small" tone={toneOf(c())}>
          {`${grouped(c().stretch.count)},`}
        </Text>
        <Text role="small" tone="secondary">
          last
        </Text>
        <Timestamp at={here(c().problem.last)} style="relative" role="small" tone="secondary" />
      </Row>
    </Column>
  )
}

// ── An agent at work ────────────────────────────────────────────────────────

export const looking = defineWidget({
  title: 'Looking into it',
  icon: 'radar',
  blurb: 'The agent looking into a problem now, and for how long',
  sizes: ['S'],
  size: 'S',
  view: LookingView,
})

function LookingView() {
  useSentinel()
  const it = () => view().looking[0]
  /** The last one that ended, while none runs. */
  const last = createMemo(() => {
    const ended = cards().filter((c) => c.look && c.look.status !== 'running' && c.look.endedAt)
    return ended.sort((a, b) => (b.look?.endedAt ?? 0) - (a.look?.endedAt ?? 0))[0]
  })
  const opened = () => (it() ?? last())?.problem.id
  return (
    <Widget testTag="looking" open={opened() ? 'problem' : 'root'} openParams={opened() ? { id: opened() ?? '' } : {}}>
      <Ready>
        <Show
          when={it()}
          fallback={
            <Show
              when={last()}
              fallback={
                <Nothing text={looks().length ? 'No agent is looking now' : 'No agent has looked into anything yet'} />
              }
            >
              {(c: Accessor<Card>) => (
                <Column weight={1}>
                  <Text role="strong" weight={1} testTag="looked">
                    {c().look?.status === 'cancelled' ? 'You stopped it' : c().found ? 'Found it' : 'No cause found'}
                  </Text>
                  <Text role="small" maxLines={2}>
                    {c().problem.title}
                  </Text>
                  <Timestamp at={here(c().look?.endedAt)} style="relative" role="small" tone="muted" />
                </Column>
              )}
            </Show>
          }
        >
          <Column weight={1}>
            <Column weight={1}>
              <Timestamp testTag="look-for" at={here(it()?.look?.startedAt)} style="elapsed" role="display" size={40} />
            </Column>
            <Text role="small" maxLines={2}>
              {it()?.problem.title ?? ''}
            </Text>
            <Text role="small" tone="muted" visible={view().looking.length > 1}>
              {`and ${view().looking.length - 1} more`}
            </Text>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── The next step ───────────────────────────────────────────────────────────

export const step = defineWidget({
  title: 'Next step',
  icon: 'radar',
  blurb: 'One problem at a time, with the thing to do about it',
  sizes: ['M'],
  size: 'M',
  view: StepView,
})

function StepView() {
  useSentinel()
  const all = createMemo(() => [...view().needs, ...view().looking])
  const [picked, setPicked] = createSignal<string | null>(null)
  // The one in front stays in front until the person asks for the next, or it waits no more.
  const held = useHeld(() => all().map((c) => c.problem.id), picked)
  const steady = useSteady(held, picked)
  const at = () => all().findIndex((c) => c.problem.id === held())
  const it = () => all()[at()] as Card | undefined
  const busy = () => isActing(held())
  const say = (c: Card) => {
    const files = c.problem.brief
    if (asksYou(c)) return 'Its agent waits for your answer in the conversation.'
    if (isLooking(c)) return `An agent is reading ${c.look?.readsCode ? 'the code and ' : ''}the last error.`
    if (c.found) return files?.hasFix ? 'The cause is found, with a fix.' : 'The cause is found.'
    return `${problemHero(c, clock(), now()).title}. ${lookedText(c)}.`
  }
  // An agent is stopped on its page: that can't be taken back, a name may be cut here, and Home shows no dialog.
  const opens = (c: Card) => isLooking(c) || c.found
  const act = (c: Card) => {
    if (opens(c)) return openProblem(c.problem.id)
    // It stays on this one while the agent looks.
    setPicked(c.problem.id)
    void findOutFromHome(c.problem, false)
  }
  return (
    <Widget
      testTag="step"
      badge={it() ? (isLooking(it() as Card) ? 'looking' : standing(it() as Card)) : null}
      tone={it() && !isLooking(it() as Card) ? toneOf(it()) : 'default'}
      open={it() ? 'problem' : 'root'}
      openParams={it() ? { id: it()?.problem.id ?? '' } : {}}
    >
      <Ready>
        <Show when={it()} fallback={<QuietFor />}>
          {(c: Accessor<Card>) => (
            <Column weight={1} gap={4}>
              <Text role="strong" maxLines={1}>
                {c().problem.title}
              </Text>
              <Text role="small" tone="secondary" maxLines={2} weight={1} testTag="step-says">
                {say(c())}
              </Text>
              <Row gap={8}>
                <Button
                  testTag="step-go"
                  kind={isLooking(c()) ? 'outline' : 'primary'}
                  weight={1}
                  loading={busy()}
                  enabled={steady() && (opens(c()) || iii.env.online)}
                  onPress={() => act(c())}
                >
                  {isLooking(c())
                    ? 'See how it goes'
                    : c().found
                      ? c().problem.brief?.hasFix
                        ? 'See why and fix it'
                        : 'See why'
                      : 'Find out why'}
                </Button>
                <Button
                  testTag="step-next"
                  kind="outline"
                  visible={all().length > 1}
                  onPress={() => setPicked(all()[(at() + 1) % all().length].problem.id)}
                >
                  Next
                </Button>
              </Row>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── The last 24 hours ───────────────────────────────────────────────────────

export const hours = defineWidget({
  title: 'Last 24 hours',
  icon: 'radar',
  blurb: 'The errors of each hour, and which problems they were of',
  sizes: ['M'],
  size: 'M',
  view: HoursView,
})

function HoursView() {
  useSentinel()
  const { bars, total, whole, said, selected, pick } = useLastDay()
  // There is no room here for since when it reads: the count says that there may be more.
  const all = () => (total() && !whole() ? `${grouped(total())} known` : said())
  const it = () => bars()[selected()]
  const hour = () => {
    const [first, ...rest] = it()?.inIt ?? []
    if (!first) return it()?.known ? 'No errors' : 'None known'
    const more = rest.reduce((n, r) => n + r.n, 0)
    return `${first.c.problem.title} ${first.n}${more ? `, ${more} more` : ''}`
  }
  return (
    <Widget testTag="hours" badge={reading() && !hoursError() ? all() : null} open="today">
      <Ready>
        <Show when={!hoursError()} fallback={<NoHours />}>
          <Column weight={1} gap={8}>
            <Chart
              testTag="hours-bars"
              weight={1}
              kind="bar"
              min={0}
              // Room above the tallest for the outline of the one picked.
              max={Math.max(1, ...bars().map((b) => b.n)) * 1.08}
              zeros
              series={barsOf(bars())}
              tones={bars().map((b) => b.tone)}
              labels={bars().map((b) => b.slot.label)}
              selected={total() ? selected() : undefined}
              onSelect={(i: number) => pick(i)}
            />
            <Row gap={8} testTag="hours-says">
              <Text role="codeSmall">{total() ? (it()?.slot.label ?? '') : ''}</Text>
              <Text role="small" tone="secondary" maxLines={1} weight={1}>
                {total() ? hour() : (gap(bars()[0].slot.from) ?? 'A bar for each hour with errors')}
              </Text>
            </Row>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Silenced ────────────────────────────────────────────────────────────────

export const silenced = defineWidget({
  title: 'Silenced',
  icon: 'bell',
  blurb: 'What you silenced, and how far each is from coming back',
  sizes: ['M'],
  size: 'M',
  view: SilencedView,
})

function SilencedView() {
  const w = useWidget<typeof silenced>()
  useSentinel()
  const all = () => view().silenced
  // Each is a line of text over its bar; the last line says what comes back next.
  const room = () => Math.max(1, Math.floor((w.box().h - 16) / 40))
  const next = () => {
    const [first] = all()
    const { heard, older, unread } = silencedKnown()
    // Those that can come back are first.
    if (first.ignored) return `${all().length === 1 ? 'Its worker is' : 'Their workers are'} ignored now`
    const s = silenceOf(first.problem)
    if (s) return `${grouped(s.left)} more and ${first.problem.title} comes back`
    return unread || older ? `${heard} still counted${unread ? `, ${unread}` : ''}` : 'Each is still counted'
  }
  return (
    <Widget testTag="silenced" badge={silencedMany() ? String(silencedMany()) : null} open="quiet">
      <Ready>
        <Show when={all().length} fallback={<Nothing text="Nothing is silenced" />}>
          <Column weight={1} gap={10}>
            <Column weight={1} gap={10}>
              <For each={all().slice(0, room())}>{(c) => <Silent card={c} />}</For>
            </Column>
            <Text testTag="silenced-next" role="small" tone="muted" maxLines={1}>
              {next()}
            </Text>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

function Silent(props: { card: Card }) {
  const p = () => props.card.problem
  const n = () => silentCount(props.card)
  return (
    <Column gap={4}>
      <Row gap={8}>
        <Text weight={1} maxLines={1}>
          {p().title}
        </Text>
        <Text role="codeSmall" tone={n().close ? 'warning' : 'muted'}>
          {props.card.ignored ? 'its worker is ignored' : n().text}
        </Text>
      </Row>
      <Show when={!props.card.ignored && silenceOf(p())}>
        <Progress value={near(p())} tone={n().close ? 'warning' : 'muted'} />
      </Show>
    </Column>
  )
}

// ── Found ───────────────────────────────────────────────────────────────────

export const found = defineWidget({
  title: 'Found',
  icon: 'radar',
  blurb: 'The last cause an agent found',
  sizes: ['M'],
  size: 'M',
  view: FoundView,
})

function FoundView() {
  useSentinel()
  const it = createMemo(
    () =>
      cards()
        .filter((c) => c.problem.brief && isFound(c.problem.brief))
        .sort((a, b) => (b.problem.brief?.at ?? 0) - (a.problem.brief?.at ?? 0))[0],
  )
  /** What it stands on: the list has the cause in short only. */
  const id = () => it()?.problem.id ?? ''
  const details = useOf(id, FN.get, () => (id() ? { group_id: id() } : null), readDetails)
  const foot = (c: Card) => {
    const cause = details.value()?.cause
    const proof = cause?.evidence.length ? `${count(cause.evidence.length, 'piece')} of evidence, ` : ''
    const files = cause?.fix?.files.length ?? 0
    const fix = c.problem.link
      ? 'its fix is linked'
      : c.taken
        ? 'its fix is in a chat'
        : c.problem.brief?.hasFix
          ? `a fix${files ? ` in ${count(files, 'file')}` : ''}`
          : 'no fix proposed'
    return upper(`${proof}${fix}`)
  }
  return (
    <Widget
      testTag="found"
      badge={it() ? SURE[it()?.problem.brief?.confidence ?? 'low'] : null}
      open={it() ? 'problem' : 'root'}
      openParams={it() ? { id: it()?.problem.id ?? '' } : {}}
    >
      <Ready>
        <Show when={it()} fallback={<Nothing text="No cause was found lately" />}>
          {(c: Accessor<Card>) => (
            <Column weight={1} gap={4}>
              <Text role="strong" maxLines={1}>
                {c().problem.title}
              </Text>
              <Text role="small" tone="secondary" maxLines={3} weight={1} testTag="found-says">
                {firstSentence(c().problem.brief?.summary ?? '', 200)}
              </Text>
              <Text role="small" tone="muted" maxLines={1} testTag="found-foot">
                {foot(c())}
              </Text>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Today ───────────────────────────────────────────────────────────────────

/** A dense lane's height, and what is kept under the last one for the words. */
const LANE = 24
const WORDS = 52

export const today = defineWidget({
  title: 'Today',
  icon: 'radar',
  blurb: 'Every problem of today on its hours, and which began together',
  sizes: ['M', 'L', 'XL'],
  size: 'L',
  view: TodayView,
})

function TodayView() {
  const w = useWidget<typeof today>()
  useSentinel()
  const room = () => Math.max(1, Math.floor((w.box().h - (w.size() === 'M' ? 0 : WORDS)) / LANE))
  const all = createMemo(() => laneCards(view(), true).filter((c) => c.today > 0))
  const isQuiet = (c: Card) => c.problem.status === 'ignored'
  const lanes = createMemo(() =>
    lanesOf({
      cards: all(),
      // Those with room for one of their own, and the silenced, which share the last.
      drawn: [
        ...all()
          .filter((c) => !isQuiet(c))
          .slice(0, room()),
        ...all().filter(isQuiet).slice(0, LANES),
      ],
      day: day(),
      month: month(),
      range: 1,
      window: windowOf(1, clock(), now()),
      clock: clock(),
      now: now(),
      hueOf,
      known: dayKnown(),
    }),
  )
  /** What is silenced is one lane, in no worker's colour: it is there to be seen beside the others, not one by one. */
  const tracks = createMemo((): TimelineTrack[] => {
    const quiet = new Set(view().silenced.map((c) => c.problem.id))
    const all = lanes().tracks
    const heard = all.filter((t) => !quiet.has(t.id))
    const marks = all.filter((t) => quiet.has(t.id)).flatMap((t) => t.marks)
    const last = marks.length
      ? [{ id: 'silenced', label: 'Silenced', muted: true, marks: marks.sort((a, b) => a.at - b.at) }]
      : []
    return [...heard.slice(0, room() - last.length), ...last]
  })
  const labelWidth = () => {
    const longest = Math.max(0, ...tracks().map((t) => t.label.length))
    return Math.round(Math.min(w.box().w * 0.4, Math.max(84, 24 + 7 * longest)))
  }
  return (
    <Widget testTag="today" open="day">
      <Ready>
        <Show
          when={tracks().length}
          fallback={
            hoursError() ? (
              <NoHours />
            ) : (
              <Nothing text={dayKnown() <= lanes().window.from ? 'No errors today' : 'No error of today is known'} />
            )
          }
        >
          <Column weight={1} gap={8}>
            <Timeline
              testTag="today-lanes"
              dense
              now={sameClock()}
              from={lanes().window.from}
              to={lanes().window.to}
              zone={clock().timezone}
              tracks={tracks()}
              labelWidth={labelWidth()}
              highlights={lanes().highlights}
            />
            <Column weight={1} justify="end">
              <Text testTag="today-says" role="strong" maxLines={2} visible={w.size() !== 'M'}>
                {lanesHero(lanes(), hero().title, month(), clock(), now(), 1)}
              </Text>
            </Column>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
