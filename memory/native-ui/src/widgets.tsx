/**
 * What memory puts on Home. They read what the pages read (one VM, one
 * store), so Home asks the worker once.
 */

import {
  Chart,
  Column,
  Countdown,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  defineWidget,
  For,
  iii,
  type JSX,
  ListRow,
  param,
  Row,
  Show,
  Spinner,
  Text,
  type TextRole,
  Treemap,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { type Answer, takeBack, useTurn } from './answers'
import { questions, useAsking } from './asking'
import { useKeptAll } from './hand'
import type { Memory } from './model/api'
import { pieces } from './model/find'
import { descending } from './model/order'
import type { Question } from './model/tidy'
import { count, parts, WEEKDAYS } from './model/time'
import { day, heard, left, WEEK } from './model/words'
import {
  clock,
  DAYS,
  lastDays,
  loadError,
  memories,
  memoriesOf,
  memory,
  moment,
  onDevice,
  place,
  places,
  ready,
  unread,
  useJournal,
  useMemory,
} from './store'
import { useQuestions } from './tidying'
import { Answers, Busy, openPage } from './ui'

/** The widget's view once there is something to draw; before that, why not. */
function Ready(props: { children: JSX.Element }) {
  return (
    <Show
      when={ready()}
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
      <Text testTag="widget-old" role="small" tone="warning" maxLines={1} visible={!!loadError()}>
        May be out of date
      </Text>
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

// ── New today ───────────────────────────────────────────────────────────────

export const today = defineWidget({
  title: 'New today',
  icon: 'brain',
  blurb: 'How many memories came today, beside the last two weeks',
  sizes: ['S'],
  size: 'S',
  view: TodayView,
})

function TodayView() {
  useMemory()
  useJournal()
  const days = () => lastDays(DAYS)
  const learnt = () => days()[days().length - 1]?.learnt ?? 0
  return (
    <Widget testTag="today" title="Memory" open="week">
      <Ready>
        <Column weight={1}>
          <Text testTag="today-count" role="display" size={44}>
            {String(learnt())}
          </Text>
          <Text role="small" tone={learnt() ? 'success' : 'muted'}>
            new today
          </Text>
          <Column weight={1} />
          <Chart
            testTag="today-spark"
            kind="bar"
            height={34}
            zeros
            a11yLabel="Learnt a day, the last 14 days"
            series={days().map((d) => d.learnt)}
            tones={days().map((_, i) => (i === days().length - 1 ? 'success' : 'faint'))}
          />
        </Column>
      </Ready>
    </Widget>
  )
}

// ── Runs out next ───────────────────────────────────────────────────────────

export const next = defineWidget({
  title: 'Runs out next',
  icon: 'hourglass',
  blurb: 'The memory that chats stop being told first, and when',
  sizes: ['S'],
  size: 'S',
  view: NextView,
})

function NextView() {
  const w = useWidget<typeof next>()
  useMemory()
  const m = createMemo(() => {
    const { now } = moment()
    return memories().reduce<Memory | null>(
      (first, m) =>
        m.until !== null && m.until > now && m.until < (first?.until ?? Number.POSITIVE_INFINITY) ? m : first,
      null,
    )
  })
  return (
    <Widget
      testTag="next"
      open="ending"
      openParams={m() ? { bank: m()?.bank ?? '', id: m()?.id ?? '' } : {}}
      badge={null}
    >
      <Ready>
        <Show when={m()} fallback={<Nothing text="Nothing runs out" />}>
          {(m) => (
            <Column
              weight={1}
              gap={6}
              align="center"
              justify="center"
              a11yLabel={`${m().text} ${left(m().until ?? 0, moment())}`}
            >
              <Countdown
                testTag="next-ring"
                kind="ring"
                size={Math.max(56, Math.min(92, w.box().h - 24, w.box().w))}
                from={onDevice((m().until ?? 0) - WEEK)}
                until={onDevice(m().until ?? 0)}
                hue={place(m().bank).hue}
              />
              <Text testTag="next-text" role="small" tone="secondary" align="center" maxLines={1}>
                {m().text}
              </Text>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Is this still true? ─────────────────────────────────────────────────────

export const still = defineWidget({
  title: 'Is this still true?',
  icon: 'circle-question-mark',
  blurb: 'One thing it is not sure of, answered in a tap',
  sizes: ['M'],
  size: 'M',
  view: StillView,
})

function StillView() {
  useMemory()
  const { all, looking } = useQuestions()
  const turn = useTurn()
  const [last, setLast] = createSignal<{ q: Question; answer: Answer } | null>(null)
  // Two answers to one question need the page: here are the ones a tap settles.
  const asked = () => all().filter((q) => q.keys.length === 1)
  const next = () => asked().find((q) => q.id !== turn.q()?.id) ?? null
  // Which are asked is not known until all of it was looked through; then one stays until the person moves on.
  createEffect(() => {
    if (ready() && !looking() && (!turn.q() || turn.answered())) turn.go(next())
  })
  const kept = useKeptAll(() => turn.q()?.keys ?? [])
  const m = () => kept()[0] ?? null
  const stillTrue = async () => {
    const [q, to] = [turn.q(), next()]
    const answer = await turn.give(true, 0)
    if (!q || !answer) return
    setLast({ q, answer })
    turn.go(to)
  }
  return (
    <Widget
      testTag="still"
      title={m() ? 'Is this still true?' : 'Is it still true?'}
      badge={m() && asked().length > 1 ? `1 of ${asked().length}` : null}
      open="tidy"
    >
      <Ready>
        <Show
          when={m()}
          fallback={
            <Column weight={1} justify="center" gap={4}>
              <Text testTag="still-none" role="heading" text={looking() ? 'Looking…' : 'Nothing else to ask now.'} />
              <Row align="center" gap={8} visible={last() !== null}>
                <Text role="small" tone="muted" weight={1} maxLines={1}>
                  {last()?.answer.said ?? ''}
                </Text>
                <Busy
                  testTag="still-undo"
                  kind="outline"
                  act={async () => {
                    const l = last()
                    if (!l || !(await takeBack(l.q, l.answer))) return
                    setLast(null)
                    turn.go(l.q)
                  }}
                >
                  Undo
                </Busy>
              </Row>
            </Column>
          }
        >
          {(m) => (
            <Column weight={1} gap={2}>
              <Text role="heading" maxLines={2} testTag="still-text" tone={m().gone === null ? 'default' : 'muted'}>
                {m().text}
              </Text>
              <Text role="small" tone="muted" maxLines={1} visible={!turn.news()}>
                {heard(m(), moment())}
              </Text>
              <Column weight={1} />
              <Answers news={turn.news()} about={turn.about()} got={() => turn.got(next)}>
                <Row gap={8}>
                  <Busy testTag="still-yes" kind="primary" weight={1} about={turn.about()} act={stillTrue}>
                    Still true
                  </Busy>
                  {/* Home can't ask whether it is meant: the memory's own page does it, and offers the way back. */}
                  <Busy
                    testTag="still-no"
                    kind="outline"
                    offline
                    weight={1}
                    about={turn.about()}
                    act={() => openPage(m())}
                  >
                    Forget it…
                  </Busy>
                </Row>
              </Answers>
            </Column>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── What it learnt ──────────────────────────────────────────────────────────

export const week = defineWidget({
  title: 'What it learnt',
  icon: 'brain',
  blurb: 'Seven days: what came up, and what was dropped down',
  sizes: ['M'],
  size: 'M',
  view: WeekView,
})

function WeekView() {
  const w = useWidget<typeof week>()
  useMemory()
  useJournal()
  const days = () => lastDays(7)
  const sum = (of: 'learnt' | 'dropped') => days().reduce((n, d) => n + d[of], 0)
  return (
    <Widget
      testTag="week-widget"
      title="Seven days"
      badge={ready() ? `${sum('learnt')} learnt, ${sum('dropped')} dropped` : null}
      open="week"
    >
      <Ready>
        <Chart
          testTag="week-bars"
          kind="bar"
          stack="opposed"
          axes
          zeros
          height={Math.max(72, w.box().h)}
          a11yLabel="Learnt and dropped a day, the last 7 days"
          series={[days().map((d) => d.learnt), days().map((d) => d.dropped)]}
          tones={['success', 'faint']}
          labels={days().map((d) => WEEKDAYS[parts(clock(), d.start).weekday])}
        />
      </Ready>
    </Widget>
  )
}

// ── About you ───────────────────────────────────────────────────────────────

export const you = defineWidget({
  title: 'About you',
  icon: 'user',
  blurb: 'What you say most, set bigger the more you said it',
  sizes: ['L'],
  size: 'L',
  view: YouView,
})

const FACES: TextRole[] = ['display', 'title', 'heading', 'strong', 'body']
/** About as tall as a line of each, twice, with the space under it. */
const TALL = [70, 60, 54, 48, 44]

function YouView() {
  const w = useWidget<typeof you>()
  useMemory()
  const most = createMemo(() => {
    let room = w.box().h || 300
    const recent = descending(memoriesOf(places()[0]?.bank ?? ''), (m) => m.last)
    return descending(recent, (m) => m.said)
      .slice(0, FACES.length)
      .filter((_, i) => {
        room -= TALL[i]
        return i === 0 || room >= 0
      })
  })
  return (
    <Widget testTag="you" badge={most().length > 1 ? 'Said more, set bigger' : null}>
      <Ready>
        <Show when={most().length} fallback={<Nothing text="It knows nothing about you yet" />}>
          <Column weight={1} justify="spaceBetween">
            <For each={most().map((m) => m.key)}>
              {(key, i) => (
                <Text role={FACES[i()]} maxLines={2} tone={i() > 3 ? 'secondary' : 'default'}>
                  {memory(key)?.text ?? ''}
                </Text>
              )}
            </For>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── What it is made of ──────────────────────────────────────────────────────

export const made = defineWidget({
  title: 'What it is made of',
  icon: 'layout-grid',
  blurb: 'The subjects it knows most of, each as large as its share',
  sizes: ['L'],
  size: 'L',
  view: MadeView,
})

function MadeView() {
  useMemory()
  const tiles = createMemo(() => pieces(memories(), places()))
  const open = (id: string) => {
    const [bank, about] = JSON.parse(id) as [string, string | null]
    void iii.nav.push('find', about === null ? { bank } : { bank, about })
  }
  return (
    <Widget
      testTag="made"
      badge={ready() ? count(memories().length + unread(), 'memory', 'memories') : null}
      open="find"
    >
      <Ready>
        <Show when={tiles().length} fallback={<Nothing text="It knows nothing yet" />}>
          <Treemap testTag="made-map" weight={1} a11yLabel="What it is made of" items={tiles()} onSelect={open} />
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Just learnt ─────────────────────────────────────────────────────────────

export const latest = defineWidget({
  title: 'Just learnt',
  icon: 'brain',
  blurb: 'The newest memories, and when each came',
  sizes: ['M', 'L'],
  size: 'M',
  view: LatestView,
})

const LINE = 40

function LatestView() {
  const w = useWidget<typeof latest>()
  useMemory()
  const newest = createMemo(() =>
    descending(memories(), (m) => m.first).slice(0, Math.max(1, Math.floor((w.box().h || 120) / LINE))),
  )
  /** The time says the day only when all of them are of one: the ones of the newest's. */
  const same = createMemo(() => {
    const first = newest()[0]
    return first ? newest().filter((m) => day(moment(), m.first) === day(moment(), first.first)) : []
  })
  const when = () => {
    const name = same()[0] ? day(moment(), same()[0].first) : ''
    return name.charAt(0).toUpperCase() + name.slice(1)
  }
  return (
    <Widget testTag="latest" badge={when() || null} open="week">
      <Ready>
        <Show when={same().length} fallback={<Nothing text="It learnt nothing yet" />}>
          <Column weight={1}>
            <For each={same().map((m) => m.key)}>
              {(key) => (
                <>
                  <Divider />
                  <ListRow
                    testTag={`latest:${key}`}
                    title={memory(key)?.text ?? ''}
                    time={memory(key)?.first}
                    zone={clock().timezone}
                    hue={place(memory(key)?.bank ?? '').hue}
                    onPress={() => {
                      const m = memory(key)
                      if (m) openPage(m)
                    }}
                  />
                </>
              )}
            </For>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── If you ask ──────────────────────────────────────────────────────────────

export const ask = defineWidget({
  title: 'If you ask',
  icon: 'message-circle-question-mark',
  blurb: 'A question of yours, and what a chat would be told for it',
  sizes: ['M', 'L'],
  size: 'M',
  params: {
    question: param.text({ label: 'Question', placeholder: 'The last one you tried', default: '', maxChars: 120 }),
  },
  view: AskView,
})

function AskView() {
  const w = useWidget<typeof ask>()
  useMemory()
  const asking = useAsking('', () => w.params().question || questions()[0] || '')
  const told = () => (asking.told()?.told ?? []).filter((t) => !t.memory.pinned)
  // The question's own line, then 35 a row.
  const room = () => Math.max(1, Math.floor(((w.box().h || 120) - 30) / 35))
  return (
    <Widget
      testTag="ask-widget"
      badge={asking.text() ? place(asking.bank()).name : null}
      open="ask"
      openParams={{ question: asking.text(), bank: asking.bank() }}
    >
      <Ready>
        <Show
          when={asking.text()}
          fallback={<Nothing text="Ask it something here, and see what a chat would be told." />}
        >
          <Column weight={1} gap={6}>
            <Text testTag="ask-question" role="heading" maxLines={1}>
              {asking.text()}
            </Text>
            <Column>
              <For each={told().slice(0, room())}>
                {(t, i) => (
                  <>
                    <Divider />
                    <Row gap={10} padding={[9, 0]}>
                      <Text role="codeSmall" tone="accent">
                        {String(i() + 1)}
                      </Text>
                      <Text role="small" weight={1} maxLines={1}>
                        {t.memory.text}
                      </Text>
                    </Row>
                  </>
                )}
              </For>
              <Text testTag="ask-none" tone="muted" maxLines={2} visible={!!asking.told() && !told().length}>
                No memory shares two words with it.
              </Text>
              <Text tone="warning" role="small" maxLines={2} visible={!!asking.error()}>
                {asking.error()}
              </Text>
            </Column>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
