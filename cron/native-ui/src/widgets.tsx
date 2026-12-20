/**
 * What cron puts on Home: the next run, today around a clock or on one axis,
 * what comes next, and how a schedule's last run went. They read what the
 * pages read (one VM, one store), and nothing in them ticks: the host moves
 * the hands.
 */

import {
  type Accessor,
  Button,
  Chart,
  Column,
  Countdown,
  createMemo,
  createSignal,
  Dial,
  Divider,
  defineWidget,
  For,
  type JSX,
  ListRow,
  param,
  Row,
  Show,
  Spinner,
  Text,
  Timeline,
  Timestamp,
  useWidget,
  Widget,
} from '@iii-dev/native-ui'
import { runNow } from './actions'
import type { Schedule } from './model/api'
import { boardWindow, comingUp, type Departures, departures, failures, type Next, withText } from './model/departures'
import { momentOf } from './model/fires'
import { barsOf, storyOf } from './model/runs'
import { count, listText, tookText, whenText } from './model/time'
import { dialMarks, leftToday, tracks, zoomWindow } from './model/tracks'
import { cadenceOf, detailOf, isBad, isFrequent, nameOf, stateOf, toneOf, wentText } from './model/words'
import {
  canSave,
  clock,
  hues,
  isStarting,
  listing,
  loadError,
  now,
  restore,
  schedule,
  seen,
  useCron,
  useRuns,
  useWindow,
} from './store'
import { barHue, notHereYet } from './ui'

/** What the schedule parameter is when none was picked: whichever runs next, or ran last. */
const ANY = 'any'
const params = { schedule: param.from('cron::schedules::options', { label: 'Schedule', default: ANY }) }

/** The widget's view once there is something to draw; before that, why not. */
function Ready(props: { when: unknown; error?: string; children: JSX.Element }) {
  return (
    <Show
      when={props.when}
      fallback={
        <Column weight={1} justify="center" align="center">
          <Show when={loadError() || props.error} fallback={<Spinner />}>
            <Text testTag="widget-error" role="small" tone="muted" align="center" maxLines={4}>
              {loadError() || props.error || ''}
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

/** The board's reading: what runs next and what comes after. */
function useBoard(only: Accessor<string>) {
  useCron()
  const { window, error } = useWindow(() => (listing() ? boardWindow(clock(), now()) : null), 400)
  const view = createMemo((): Departures | null => {
    const l = listing()
    const w = window()
    return l && w ? departures(l, w, hues(), now(), (s) => only() === ANY || s.id === only()) : null
  })
  return { window, error, view }
}

/** One that was picked and is not in the listing: said, not replaced by another. */
const gone = (id: string) => id !== ANY && !!listing() && !schedule(id)
/** Why it is not there: deleted, or the saved ones are not read yet. */
const goneText = () => notHereYet() ?? 'This schedule was deleted'

// ── Next run ────────────────────────────────────────────────────────────────

export const next = defineWidget({
  title: 'Next run',
  icon: 'timer',
  blurb: 'The time left until the next run, of any schedule or of one',
  sizes: ['S', 'M'],
  size: 'S',
  params,
  view: NextView,
})

function NextView() {
  const w = useWidget<typeof next>()
  const id = () => w.params().schedule || ANY
  const { view, error } = useBoard(id)
  const run = () => view()?.next ?? null
  const of = () => run()?.schedule ?? schedule(id())
  const ring = () => Math.max(64, Math.min(w.box().w, w.box().h) - (w.size() === 'S' ? 44 : 36))
  return (
    <Widget
      testTag="next"
      title={of() ? nameOf(of() as Schedule) : 'Next run'}
      open={of() ? 'schedule' : 'root'}
      openParams={of() ? { id: of()?.id ?? '' } : {}}
    >
      <Ready when={view()} error={error()}>
        <Show
          when={run()}
          fallback={
            <Nothing
              text={
                gone(id())
                  ? goneText()
                  : of()?.enabled
                    ? cadenceOf(of() as Schedule, clock(), now())
                    : of()
                      ? stateOf(of() as Schedule)
                      : 'Nothing is scheduled'
              }
            />
          }
        >
          {(r: Accessor<Next>) => (
            <Row weight={1} gap={16} align="center" justify="center">
              <Countdown
                testTag="next-ring"
                kind="ring"
                size={ring()}
                from={r().from}
                until={r().at}
                hue={hues().get(r().schedule.id)}
              />
              <Show when={w.size() === 'M'}>
                <Column weight={1} gap={4}>
                  <Timestamp at={r().at} style="time" role="title" />
                  <Text tone="muted" maxLines={2}>
                    {detailOf(r().schedule, clock(), now())}
                  </Text>
                  <Text role="small" tone="warning" maxLines={2} visible={r().others.length > 0}>
                    {`Together with ${withText(r().others)}`}
                  </Text>
                </Column>
              </Show>
            </Row>
          )}
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Around the clock ────────────────────────────────────────────────────────

export const day = defineWidget({
  title: 'Around the clock',
  icon: 'clock',
  blurb: 'Today’s runs around a clock: what ran, what failed, what is to come',
  sizes: ['S', 'L'],
  size: 'S',
  view: DayView,
})

function DayView() {
  const w = useWidget<typeof day>()
  const { window, error } = useBoard(() => ANY)
  const marks = createMemo(() => {
    const l = listing()
    const win = window()
    return l && win ? dialMarks(l, win, hues(), now()) : []
  })
  const [picked, setPicked] = createSignal<string | null>(null)
  const said = () => marks().find((m) => m.id === picked())?.label
  return (
    <Widget testTag="day">
      <Ready when={window()} error={error()}>
        <Column weight={1} gap={8} align="center" justify="center">
          <Dial
            testTag="dial"
            now
            zone={clock().timezone}
            size={Math.max(96, Math.min(320, w.box().w, w.box().h - (w.size() === 'L' ? 28 : 0)))}
            marks={marks()}
            onSelect={(mark: string) => setPicked(mark)}
          />
          <Text testTag="dial-said" role="small" tone="muted" maxLines={1} visible={w.size() === 'L'}>
            {said() ??
              dayText(
                marks().length,
                (listing()?.schedules ?? []).filter((s) => s.enabled && isFrequent(s)),
              )}
          </Text>
        </Column>
      </Ready>
    </Widget>
  )
}

/** Under the dial: how many runs are on it, and the ones that run all day, which are not. */
function dayText(marks: number, often: readonly Schedule[]): string {
  if (!often.length) return marks ? count(marks, 'run') : 'Nothing runs today'
  if (marks) return `${count(marks, 'run')}, besides ${often.length} all day`
  return often.length > 2
    ? `${often.length} schedules run all day`
    : `${listText(often.map(nameOf))} run${often.length === 1 ? 's' : ''} all day`
}

// ── Today ───────────────────────────────────────────────────────────────────

/** A dense lane's height, and what is kept clear under the last one. */
const LANE = 24

export const today = defineWidget({
  title: 'Today',
  icon: 'calendar-clock',
  blurb: 'Every schedule on today’s hours: what ran, what failed, what is left',
  sizes: ['M', 'L', 'XL'],
  size: 'M',
  view: TodayView,
})

function TodayView() {
  const w = useWidget<typeof today>()
  useCron()
  const { window, error } = useWindow(() => (listing() ? zoomWindow(1, clock(), now()) : null), 100)
  const view = createMemo(() => {
    const l = listing()
    const win = window()
    return l && win ? tracks(l, win, hues(), 1, now()) : null
  })
  const lanes = () => (view()?.tracks ?? []).filter((t) => t.marks.length || t.band)
  const badge = () => {
    const l = listing()
    const win = window()
    if (!l || !win) return null
    const { left, failed } = leftToday(l, win, now())
    return failed ? `${failed} failed, ${left} left` : `${count(left, 'run')} left`
  }
  return (
    <Widget testTag="today" badge={badge()} tone={badge()?.includes('failed') ? 'danger' : 'default'}>
      <Ready when={view()} error={error()}>
        <Show when={lanes().length} fallback={<Nothing text="Nothing runs today" />}>
          <Timeline
            testTag="lanes"
            dense
            now
            from={view()?.from}
            to={view()?.to}
            zone={clock().timezone}
            tracks={lanes().slice(0, Math.max(1, Math.floor(w.box().h / LANE)))}
            highlights={view()?.highlights ?? []}
          />
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Coming up ───────────────────────────────────────────────────────────────

const ROW = 58
const LINE = 28

export const soon = defineWidget({
  title: 'Coming up',
  icon: 'calendar',
  blurb: 'The next runs in order, and what failed since you looked',
  sizes: ['M', 'L'],
  size: 'L',
  view: SoonView,
})

function SoonView() {
  const w = useWidget<typeof soon>()
  const { window, error, view } = useBoard(() => ANY)
  void restore()
  const failed = createMemo(() => {
    const l = listing()
    const win = window()
    return l && win ? failures(l, win, seen(), now()) : []
  })
  const rows = () => {
    const d = view()
    const room = Math.max(1, Math.floor((w.box().h - (failed().length ? LINE : 0)) / ROW))
    return d ? comingUp(d, clock(), now(), hues(), room) : []
  }
  const line = () => {
    const [f, ...others] = failed()
    if (!f) return ''
    if (others.length) return `${others.length + 1} schedules failed since you looked`
    const at = whenText(clock(), f.at, now()).replace(/^Today at /, '')
    return `${nameOf(f.schedule)} failed ${f.times > 1 ? `${f.times} times, last` : 'once,'} at ${at}`
  }
  return (
    <Widget testTag="soon">
      <Ready when={view()} error={error()}>
        <Column weight={1}>
          <Show when={rows().length} fallback={<Nothing text="Nothing is scheduled" />}>
            <For each={rows()}>
              {(r) => (
                <ListRow
                  testTag={`soon:${r.key}`}
                  time={r.at ?? undefined}
                  zone={clock().timezone}
                  timeTone={r.together ? 'warning' : 'default'}
                  hue={r.hue}
                  title={r.title}
                  subtitle={r.detail}
                  trailing={<Countdown kind="text" until={r.at ?? undefined} role="codeSmall" tone="muted" />}
                />
              )}
            </For>
          </Show>
        </Column>
        <Show when={line()}>
          <Divider />
          <Text testTag="soon-failed" role="small" tone="danger" maxLines={1}>
            {line()}
          </Text>
        </Show>
      </Ready>
    </Widget>
  )
}

// ── Last run ────────────────────────────────────────────────────────────────

export const last = defineWidget({
  title: 'Last run',
  icon: 'check-check',
  blurb: 'How a saved schedule’s last run went, and the ones before it',
  sizes: ['S', 'M', 'L'],
  size: 'M',
  params,
  view: LastView,
})

function LastView() {
  const w = useWidget<typeof last>()
  useCron()
  const id = () => w.params().schedule || ANY
  const of = createMemo(() => {
    if (id() !== ANY) return schedule(id())
    const ran = (s: Schedule) => (s.saved?.last ? momentOf(s.saved.last) : -1)
    return (listing()?.schedules ?? [])
      .filter((s) => s.saved?.last)
      .reduce<Schedule | undefined>((a, b) => (a && ran(a) >= ran(b) ? a : b), undefined)
  })
  const run = () => of()?.saved?.last ?? null
  const { runs } = useRuns(() => (w.size() === 'S' ? null : (of()?.id ?? null)), 25)
  const bars = createMemo(() => {
    const answer = runs()
    return answer?.runs.length ? barsOf(answer, 24, clock(), now()) : null
  })
  const headline = () => {
    const r = run()
    if (!r) return ''
    return r.tookMs === null ? wentText(r) : `${wentText(r)} ${isBad(r.status) ? 'after' : 'in'} ${tookText(r.tookMs)}`
  }
  const story = () => {
    const b = bars()
    const at = b?.runs.findIndex((r) => r.id === run()?.id) ?? -1
    return b && at >= 0 ? storyOf(b, at, clock()).note : (run()?.error ?? '')
  }
  const when = () => {
    const r = run()
    return r ? whenText(clock(), momentOf(r), now()) : ''
  }
  return (
    <Widget
      testTag="last"
      title={of() ? nameOf(of() as Schedule) : 'Last run'}
      badge={w.size() === 'S' ? null : when()}
      tone={run() && isBad(run()?.status ?? 'ok') ? 'danger' : 'default'}
      open={of() ? 'schedule' : 'root'}
      openParams={of() ? { id: of()?.id ?? '' } : {}}
    >
      <Ready when={listing()}>
        <Show
          when={run()}
          fallback={
            <Nothing text={gone(id()) ? goneText() : of() ? 'It has not run yet' : 'No saved schedule has run yet'} />
          }
        >
          <Column weight={1} gap={8}>
            <Text testTag="last-headline" role="heading" tone={toneOf(run()?.status ?? 'ok')} maxLines={2}>
              {headline()}
            </Text>
            <Text role="small" tone="muted" visible={w.size() === 'S'}>
              {when()}
            </Text>
            <Text
              testTag="last-note"
              role="small"
              tone="secondary"
              maxLines={4}
              visible={w.size() === 'L' && !!story()}
            >
              {story()}
            </Text>
            <Show when={w.size() !== 'S' && bars()}>
              <Chart
                testTag="last-bars"
                weight={1}
                kind="bar"
                series={bars()?.seconds ?? []}
                tones={bars()?.tones ?? []}
                hues={[barHue(hues().get(of()?.id ?? ''))]}
                min={0}
                max={bars()?.max}
              />
              <Text role="small" tone="muted">
                {bars()?.passed ?? ''}
              </Text>
            </Show>
            <Show when={w.size() === 'L' && of()?.saved}>
              <Button
                testTag="last-run"
                kind="outline"
                small
                icon="circle-play"
                enabled={canSave()}
                loading={!!of() && isStarting(of()?.id ?? '')}
                onPress={() => {
                  const s = of()
                  if (s) void runNow(s)
                }}
              >
                Run now
              </Button>
            </Show>
          </Column>
        </Show>
      </Ready>
    </Widget>
  )
}
