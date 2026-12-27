/**
 * What the queue puts on Home: what needs a person and the button that
 * settles it, how long one sent now waits, a queue moving, all of them, and
 * what was done since the last visit. They read what the pages read (one VM,
 * one store).
 */

import {
  type Accessor,
  Badge,
  Button,
  Column,
  createMemo,
  Divider,
  defineWidget,
  For,
  type Hue,
  iii,
  type JSX,
  Meter,
  param,
  Row,
  Show,
  Spinner,
  Text,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { putBack } from './actions'
import { type Aim, createOpening, useAim } from './aim'
import { FewButtons, isFew, Names, trialText, worksText } from './few'
import { BackButton, calmText, Kinds, manyText, shapeOf, stuckText, troubled, usable } from './many'
import type { Queue } from './model/api'
import { isExpired, kindText } from './model/letters'
import { clearText, isHeld, lineText, missedText, paceOf, scaleOf, sentText, sinceBase, waitOf } from './model/pace'
import { clockTime, count, grouped, spanText, whenText } from './model/time'
import { bigWait, longest, Spark } from './pages/all'
import { PaceChart, WhenSent } from './parts'
import {
  base,
  clock,
  deadCount,
  deadKnown,
  hueOfQueue,
  lettersOf,
  loadError,
  now,
  overview,
  queueOf,
  queues,
  readingOf,
  trialOf,
  useLetters,
  useQueues,
} from './store'
import { type Ask, Figure, figureSize, footOf, NoTotals, transportName } from './ui'

/** What the queue parameter is when none was picked: where the wait is longest. */
/** How large a widget's figure is: about 140 dp for it in a small one, with its unit in some, 320 in a large one. */
const SMALL = [
  [5, 44],
  [6, 36],
] as const
const SMALL_UNIT = [
  [3, 44],
  [5, 32],
] as const
const LARGE = [[9, 44]] as const

const ANY = 'any'
const params = { queue: param.from('queue::options', { label: 'Queue', default: ANY }) }

/** The widget's view once there is something to draw; before that, why not. */
function Ready(props: { children: JSX.Element }) {
  return (
    <Show
      when={overview()}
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
    <Text testTag="widget-empty" tone="muted" align="center" maxLines={3}>
      {props.text}
    </Text>
  </Column>
)

/** The queue of the parameter: the picked one, or the one that waits longest. */
const useQueue = (id: Accessor<string>) => createMemo(() => (id() === ANY ? longest() : queueOf(id())))
const noQueue = (id: string) =>
  id === ANY ? 'No queues yet' : `${id} is not here any more. Pick another in this widget’s settings.`

// ── Needs you ───────────────────────────────────────────────────────────────

export const needs = defineWidget({
  title: 'Needs you',
  icon: 'layers',
  blurb: 'Where messages gave up, with the button that puts them back',
  sizes: ['M', 'L'],
  size: 'L',
  view: NeedsView,
})

function NeedsView() {
  const w = useWidget<typeof needs>()
  useQueues()
  /** At M the quickest to settle, at L the one with most of them. */
  const q = () => {
    const all = troubled()
    return w.size() === 'M' ? all[0] : all[all.length - 1]
  }
  useLetters(() => (q() ? [(q() as Queue).name] : []))
  // One for the widget: by itself it goes to another queue, and from a few to many.
  const aim = useAim({
    letters: () => lettersOf(q()?.name ?? ''),
    what: () => `${w.size()}\n${q()?.name}\n${q() ? shapeOf(q() as Queue) : ''}`,
    opening: createOpening(),
  })
  const others = () => troubled().length - 1
  return (
    <Widget
      testTag="needs"
      title={q()?.name ?? 'Needs you'}
      subtitle={others() > 0 ? `and ${count(others(), 'more queue')}` : undefined}
      badge={q() ? `${grouped(deadCount(q() as Queue))} gave up` : undefined}
      open={q() && !isFew(q() as Queue) ? 'gave-up' : q() ? 'queue' : 'root'}
      openParams={q() ? { queue: (q() as Queue).name } : {}}
    >
      <Ready>
        <Show when={q()} fallback={<Calm />}>
          {(queue) => (
            <Show when={w.size() === 'L'} fallback={<NeedsShort queue={queue()} aim={aim} />}>
              <NeedsLong queue={queue()} aim={aim} height={w.box().h} />
            </Show>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

/** Nobody is needed: said, with how much went through. */
function Calm() {
  const told = () => queues().every(deadKnown)
  const said = () => {
    const all = queues()
    if (!all.length) return 'No queues yet'
    const done = all.reduce((n, q) => n + (paceOf(q)?.done ?? 0), 0)
    return stuckText() ?? (done ? `${grouped(done)} done in the last minutes.` : calmText())
  }
  return (
    <Column weight={1} gap={4} justify="center" testTag="calm">
      <Text role="heading">{!told() ? 'Nothing to show' : stuckText() ? 'Nothing gave up' : 'Nothing needs you'}</Text>
      <Text tone="muted" maxLines={3}>
        {said()}
      </Text>
    </Column>
  )
}

function NeedsShort(props: { queue: Queue; aim: Accessor<Aim> }) {
  const name = () => props.queue.name
  const text = () => {
    const trial = trialOf(name())
    if (isFew(props.queue)) {
      if (trial) return trialText(props.queue, trial)
      return worksText(props.queue) ?? sentText(lettersOf(name()), clock(), now())
    }
    return manyText(props.queue)
  }
  return (
    <Column weight={1} gap={8} justify="spaceBetween">
      <Show
        when={isFew(props.queue) && lettersOf(name()).length <= 3}
        fallback={<Kinds queue={name()} legend={false} />}
      >
        <Names queue={props.queue} />
      </Show>
      <Text role="small" tone="muted" maxLines={1} testTag="needs-text">
        {text()}
      </Text>
      <Show when={isFew(props.queue)} fallback={<BackButtons queue={props.queue} aim={props.aim} />}>
        <FewButtons queue={props.queue} aim={props.aim} small />
      </Show>
    </Column>
  )
}

function NeedsLong(props: { queue: Queue; aim: Accessor<Aim>; height: number }) {
  const name = () => props.queue.name
  const few = () => isFew(props.queue)
  const reading = () => readingOf(name())
  const kinds = () => {
    const letters = lettersOf(name())
    return reading().kinds.map((k) => {
      const gone = letters.filter((l) => kindText(l, reading()) === k.value && isExpired(l, reading(), now())).length
      return { ...k, note: gone === k.count ? 'all expired' : gone ? `${gone} expired` : '' }
    })
  }
  const text = () => {
    const trial = trialOf(name())
    return few() && trial ? trialText(props.queue, trial) : manyText(props.queue)
  }
  return (
    <Column weight={1} gap={10}>
      <Column gap={2}>
        <Text role="heading" testTag="needs-title">
          {`${count(deadCount(props.queue), 'message')} gave up`}
        </Text>
        <Text role="small" tone="muted" maxLines={2} testTag="needs-text">
          {text()}
        </Text>
      </Column>
      <Show when={few()} fallback={<Kinds queue={name()} legend={false} />}>
        <Names queue={props.queue} />
      </Show>
      <Column gap={8} weight={1} visible={!few()}>
        <For each={kinds().slice(0, props.height > 230 ? 4 : 2)}>
          {(k) => (
            <Row gap={8} align="center">
              <Badge hue={k.hue}>{k.value}</Badge>
              <Text role="small" tone="muted" weight={1} align="end" maxLines={1}>
                {k.note}
              </Text>
              <Text role="code">{String(k.count)}</Text>
            </Row>
          )}
        </For>
      </Column>
      <Show when={few()}>
        <Column weight={1} />
      </Show>
      <Show when={few()} fallback={<BackButtons queue={props.queue} aim={props.aim} />}>
        <FewButtons queue={props.queue} aim={props.aim} small />
      </Show>
    </Column>
  )
}

/**
 * A widget can't ask: the ones that make sense go back, and the toast has the way out. What a page asks about,
 * throwing away or putting back more than is read here, is for the page.
 */
function BackButtons(props: { queue: Queue; aim: Accessor<Aim> }) {
  const some = () => shapeOf(props.queue) === 'some'
  const back = ({ queue, letters, came }: Ask) => void putBack(queue, usable(queue, letters), came)
  return (
    <Row gap={8}>
      <Show when={some()}>
        <BackButton queue={props.queue} aim={props.aim} small ask={back} />
      </Show>
      <Button
        testTag={`look-${props.queue.name}`}
        kind={some() ? 'outline' : 'primary'}
        weight={some() ? 0 : 1}
        small
        onPress={() => void iii.nav.push('gave-up', { queue: props.queue.name })}
      >
        {some() ? 'Look first' : 'Look at them'}
      </Button>
    </Row>
  )
}

// ── Gave up ─────────────────────────────────────────────────────────────────

export const gaveUp = defineWidget({
  title: 'Gave up',
  icon: 'inbox',
  blurb: 'How many messages gave up, in every queue',
  sizes: ['S'],
  size: 'S',
  view: GaveUpView,
})

function GaveUpView() {
  useQueues()
  const dead = () => [...troubled()].reverse()
  const total = () => dead().reduce((n, q) => n + deadCount(q), 0)
  const only = () => (dead().length === 1 ? dead()[0].name : null)
  const told = () => queues().every(deadKnown)
  const where = () => {
    if (total()) return `in ${only() ?? count(dead().length, 'queue')}`
    if (!told()) return `${transportName()} doesn’t say`
    return stuckText() ? 'nothing gave up' : 'nothing needs you'
  }
  return (
    <Widget testTag="gave-up" open={only() ? 'gave-up' : 'root'} openParams={only() ? { queue: only() } : {}}>
      <Ready>
        <Column weight={1} justify="spaceBetween">
          <Column>
            <Figure testTag="gave-up-count" text={total() || told() ? grouped(total()) : '–'} fits={SMALL} />
            <Text role="small" tone="muted" maxLines={1} testTag="gave-up-where">
              {where()}
            </Text>
          </Column>
          <Meter
            visible={total() > 0}
            values={dead().map(deadCount)}
            hues={dead().map((q): Hue => hueOfQueue(q.name))}
            labels={dead().map((q) => q.name)}
          />
        </Column>
      </Ready>
    </Widget>
  )
}

// ── The wait ────────────────────────────────────────────────────────────────

export const wait = defineWidget({
  title: 'Wait now',
  icon: 'hourglass',
  blurb: 'How long one sent now waits, in a queue or where it is longest',
  sizes: ['S'],
  size: 'S',
  params,
  view: WaitView,
})

/** How many waited at the end of each stretch, from how many wait now and what came and went. */
export function waitedOf(q: Queue): number[] {
  const r = q.recent
  if (!r || q.waiting === null) return []
  const all = [q.waiting]
  for (let i = r.done.length - 1; i > 0; i--) {
    all.unshift(Math.max(0, all[0] - (r.arrived[i] ?? 0) + r.done[i] + (r.gaveUp[i] ?? 0)))
  }
  return all
}

function WaitView() {
  const w = useWidget<typeof wait>()
  useQueues()
  const id = () => w.params().queue || ANY
  const q = useQueue(id)
  const under = () => {
    const queue = q()
    if (!queue) return ''
    if (queue.waiting === null) return 'not told'
    if (queue.unheard) return 'nobody listens'
    if (isHeld(queue)) return 'none is done'
    if (missedText(queue)) return 'nobody runs them'
    return (
      clearText(queue, clock(), now()) ?? (waitOf(queue) === 0 ? 'next in line' : lineText(queue, now()).split(', ')[0])
    )
  }
  return (
    <Widget
      testTag="wait"
      title={q()?.name ?? 'Wait now'}
      open={q() ? 'queue' : 'root'}
      openParams={q() ? { queue: q()?.name ?? '' } : {}}
    >
      <Ready>
        <Show when={q()} fallback={<Nothing text={noQueue(id())} />}>
          {(queue) => (
            <Column weight={1} justify="spaceBetween">
              <Column>
                <Row gap={4} align="end">
                  <Figure testTag="wait-value" text={bigWait(queue()).value} fits={SMALL_UNIT} />
                  <Text
                    role="heading"
                    padding={[0, 0, footOf(figureSize(bigWait(queue()).value, SMALL_UNIT), 5), 0]}
                    visible={!!bigWait(queue()).unit}
                  >
                    {bigWait(queue()).unit}
                  </Text>
                </Row>
                <Text role="small" tone="muted" maxLines={1} testTag="wait-under">
                  {under()}
                </Text>
              </Column>
              <Waited queue={queue()} width={w.box().w} />
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

const Waited = (props: { queue: Queue; width: number }) => (
  <Spark queue={props.queue} width={Math.max(60, props.width)} series={waitedOf(props.queue).slice(-24)} />
)

// ── Live ────────────────────────────────────────────────────────────────────

export const live = defineWidget({
  title: 'Live',
  icon: 'activity',
  blurb: 'What arrives and what is done in a queue, every ten seconds',
  sizes: ['M', 'L'],
  size: 'M',
  params,
  view: LiveView,
})

function LiveView() {
  const w = useWidget<typeof live>()
  useQueues()
  const id = () => w.params().queue || ANY
  const q = useQueue(id)
  /** Under the chart: what arrives, what is done. */
  const LEGEND = 28
  return (
    <Widget
      testTag="live"
      title={q()?.name ?? 'Live'}
      badge={q()?.waiting ? `${grouped(q()?.waiting as number)} wait` : undefined}
      open={q() ? 'queue' : 'root'}
      openParams={q() ? { queue: q()?.name ?? '' } : {}}
    >
      <Ready>
        <Show when={q()} fallback={<Nothing text={noQueue(id())} />}>
          {(queue) => (
            <Show
              when={paceOf(queue())}
              fallback={
                queue().delivered === null ? (
                  <NoTotals queue={queue()} />
                ) : (
                  <Nothing text="Its first minute is being counted" />
                )
              }
            >
              <PaceChart queue={queue()} legend quiet height={Math.max(60, w.box().h - LEGEND)} testTag="live-chart" />
            </Show>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── All queues ──────────────────────────────────────────────────────────────

export const all = defineWidget({
  title: 'All queues',
  icon: 'list',
  blurb: 'Each queue with what gave up and what it did in the last minutes',
  sizes: ['L', 'XL'],
  size: 'L',
  view: AllView,
})

function AllView() {
  const w = useWidget<typeof all>()
  useQueues()
  const ROW = 40
  /** What gave up first, then the longest lines, then by name: the ones that fit. */
  const rows = () =>
    [...queues()].sort(
      (a, b) => deadCount(b) - deadCount(a) || (b.waiting ?? 0) - (a.waiting ?? 0) || (a.name < b.name ? -1 : 1),
    )
  const room = () => Math.max(1, Math.floor(w.box().h / ROW))
  const lastText = () => {
    const span = Math.max(0, ...queues().map((q) => paceOf(q)?.span ?? 0))
    return span ? `last ${spanText(span)}` : undefined
  }
  const shown = () => (rows().length > room() ? rows().slice(0, room() - 1) : rows())
  return (
    <Widget testTag="all" subtitle={lastText()} open="all">
      <Ready>
        <Show when={queues().length} fallback={<Nothing text="No queues yet" />}>
          <Column weight={1}>
            <For each={shown()}>
              {(q, i) => (
                <>
                  <Show when={i() > 0}>
                    <Divider />
                  </Show>
                  <Row gap={8} align="center" height={ROW - 1} testTag={`all-${q.name}`}>
                    <Text weight={1} maxLines={1}>
                      {q.name}
                    </Text>
                    <Badge variant="alert" visible={deadCount(q) > 0}>
                      {grouped(deadCount(q))}
                    </Badge>
                    <Spark
                      queue={q}
                      width={w.size() === 'XL' ? 240 : 84}
                      bars={w.size() === 'XL' ? 30 : 15}
                      top={scaleOf(queues()).down}
                    />
                  </Row>
                </>
              )}
            </For>
            <Text role="small" tone="muted" visible={shown().length < rows().length} testTag="all-more">
              {`and ${count(rows().length - shown().length, 'more')}`.replace('mores', 'more')}
            </Text>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Since you looked ────────────────────────────────────────────────────────

export const day = defineWidget({
  title: 'Since you looked',
  icon: 'history',
  blurb: 'What a queue handled since your last visit, and what gave up',
  sizes: ['L'],
  size: 'L',
  params,
  view: DayView,
})

function DayView() {
  const w = useWidget<typeof day>()
  useQueues()
  const id = () => w.params().queue || ANY
  const q = useQueue(id)
  const since = () => {
    const [queue, from] = [q(), base()]
    const s = queue && from ? sinceBase(queue, from) : null
    return s && from && now() - from.at > 60_000 ? { ...s, at: from.at } : null
  }
  const facts = (queue: Queue): [string, string, boolean][] => {
    const clear = clearText(queue, clock(), now())
    return [
      ['gave up', grouped(deadCount(queue)), deadCount(queue) > 0],
      ['in line now', queue.waiting === null ? 'not told' : grouped(queue.waiting), false],
      ...(clear
        ? [['clear at about', clear.replace('clear at ', '').replace('clear ', ''), false] as [string, string, boolean]]
        : []),
    ]
  }
  const handled = (queue: Queue) => grouped(since()?.done ?? paceOf(queue)?.done ?? 0)
  return (
    <Widget
      testTag="day"
      title={q()?.name ?? 'Since you looked'}
      subtitle={since() ? `since ${whenText(clock(), since()?.at ?? 0, now())}` : undefined}
      open={q() ? 'queue' : 'root'}
      openParams={q() ? { queue: q()?.name ?? '' } : {}}
    >
      <Ready>
        <Show when={q()} fallback={<Nothing text={noQueue(id())} />}>
          {(queue) => (
            <Show when={queue().delivered !== null} fallback={<NoTotals queue={queue()} />}>
              <Column weight={1} gap={8}>
                <Row gap={8} align="end">
                  <Figure testTag="day-done" text={handled(queue())} fits={LARGE} />
                  <Text
                    tone="muted"
                    weight={1}
                    maxLines={1}
                    padding={[0, 0, footOf(figureSize(handled(queue()), LARGE), 5), 0]}
                  >
                    {since()
                      ? 'handled'
                      : `handled since ${clockTime(clock(), (queue().recent?.until ?? now()) - (paceOf(queue())?.span ?? 0))}`}
                  </Text>
                </Row>
                <For each={facts(queue())}>
                  {([name, value, bad]) => (
                    <Row gap={8} align="center">
                      <Text tone="secondary" weight={1} maxLines={1}>
                        {name}
                      </Text>
                      <Text role="code" tone={bad ? 'danger' : 'default'}>
                        {value}
                      </Text>
                    </Row>
                  )}
                </For>
                <Column weight={1} />
                <WhenSent queue={queue()} bare />
              </Column>
            </Show>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}
