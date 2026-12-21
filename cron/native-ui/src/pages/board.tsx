/**
 * The departures (C1), on a narrow window: the next run counting down, what
 * fires every few seconds as a live row, later today, tomorrow, the rest
 * once each. A failure stays on top until it is opened. One List, so a
 * hundred schedules scroll like ten.
 */

import {
  type Accessor,
  Button,
  Card,
  Chart,
  Column,
  Countdown,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  For,
  type Hue,
  Icon,
  iii,
  List,
  ListRow,
  onCleanup,
  Row,
  Show,
  Text,
  type Tone,
} from '@iii-dev/native-ui'
import { open, runNow, scheduleMenu } from '../actions'
import type { Schedule, Skip, Window } from '../model/api'
import { boardWindow, departures, type Failure, failures, type Next, withText } from '../model/departures'
import { LIVE_MINUTES, liveBars } from '../model/runs'
import { daysAway, dayText, grouped, MINUTE, SECOND } from '../model/time'
import { cadenceOf, detailOf, nameOf, skippedText, stamp } from '../model/words'
import { canSave, clock, hues, isStarting, listing, load, now, schedule, seen, useReasons, useWindow } from '../store'
import { isWide, Moment, SkipButton, Waiting } from '../ui'

interface BoardRow {
  key: string
  /** 0 a heading, 1 a departure. */
  kind: 0 | 1
  title: string
  detail: string
  at: number | null
  /** What the row counts down to: not a time that is skipped. */
  until: number | null
  hue: Hue
  timeTone: Tone
  ids: readonly string[]
}

export function Board(props: { matches: (s: Schedule) => boolean; searching: boolean }) {
  const range = () => (listing() ? boardWindow(clock(), now()) : null)
  const { window, error } = useWindow(range, 400)
  const view = createMemo(() => {
    const l = listing()
    const w = window()
    return l && w ? departures(l, w, hues(), now(), props.matches) : null
  })

  const rows = createList<BoardRow>({ key: 'key', kind: 'kind' })
  createEffect(() => {
    const out: BoardRow[] = []
    for (const section of view()?.sections ?? []) {
      out.push({
        key: section.key,
        kind: 0,
        title: section.title,
        detail: section.more ?? '',
        at: null,
        until: null,
        hue: 'none',
        timeTone: 'default',
        ids: [],
      })
      for (const r of section.rows) {
        const { key, title, detail, at, hue, ids } = r
        const timeTone = r.together ? 'warning' : r.skipped ? 'muted' : 'default'
        out.push({ key, kind: 1, title, detail, at, until: r.skipped ? null : at, hue, ids, timeTone })
      }
    }
    rows.set(out)
  })

  const [pulling, setPulling] = createSignal(false)
  const refresh = () => {
    setPulling(true)
    void load().finally(() => setPulling(false))
  }

  return (
    <Show
      when={view()}
      fallback={
        <Show when={error()} fallback={<Waiting what="the schedules" />}>
          <EmptyState
            testTag="error"
            icon="clock"
            title="Couldn’t read when they run"
            description={error()}
            actions={
              <Button testTag="retry" small onPress={() => void load()}>
                Retry
              </Button>
            }
          />
        </Show>
      }
    >
      <List
        testTag="board"
        weight={1}
        source={rows}
        refreshing={pulling()}
        onRefresh={refresh}
        header={
          // A ListRow has its own inset: the rows of the skipped are not in the page's margin, so their text starts where the rest does.
          <Column gap={16} padding={[16, 0, 4, 0]}>
            <Column gap={16} padding={[0, 16]}>
              <Failures window={window() as Window} />
              <Show when={view()?.next}>{(next: Accessor<Next>) => <NextRun next={next()} />}</Show>
            </Column>
            <Show when={view()?.skipped.length}>
              <Column testTag="skipped">
                <For each={view()?.skipped ?? []}>
                  {(s) => <Skipped {...s} undo={s.schedule.id !== view()?.next?.schedule.id} />}
                </For>
              </Column>
            </Show>
            <Column gap={16} padding={[0, 16]} visible={!!view()?.live.length}>
              <For each={view()?.live ?? []}>{(s) => <LiveRow schedule={s} window={window() as Window} />}</For>
            </Column>
          </Column>
        }
        templates={[
          (row) => (
            <Row gap={12} padding={[20, 16, 6, 16]} align="center">
              {/* The heading stays whole: how many more gives way. */}
              <Text role="micro" tone="muted" maxLines={1} text={row.title} />
              <Text role="small" tone="muted" maxLines={1} weight={1} align="end" text={row.detail} />
            </Row>
          ),
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.detail}
              time={row.at}
              timeTone={row.timeTone}
              hue={row.hue}
              zone={clock().timezone}
              trailing={<Countdown kind="text" until={row.until} role="codeSmall" tone="muted" />}
              onPress={(item: BoardRow) => void choose(item)}
              onLongPress={(item: BoardRow) => void choose(item, true)}
            />
          ),
        ]}
        empty={
          <Show when={!view()?.next && !view()?.skipped.length && !view()?.live.length}>
            <EmptyState
              testTag="empty"
              icon={props.searching ? 'search' : 'clock'}
              title={props.searching ? 'No schedule matches' : 'Nothing is scheduled'}
              description={
                props.searching
                  ? 'It looks in their names, what they call and whose they are.'
                  : 'The ones you make are here, with the ones workers set in their code and the ones chats ask for.'
              }
              actions={
                <Button
                  testTag="empty-new"
                  small
                  icon="plus"
                  visible={!props.searching && canSave()}
                  onPress={() => void iii.nav.push('new')}
                >
                  New schedule
                </Button>
              }
            />
          </Show>
        }
      />
    </Show>
  )
}

/** Opens a row's schedule, or its menu; a row that stands for several asks which. */
async function choose(row: BoardRow, menu = false): Promise<void> {
  const all = row.ids.map(schedule).filter((s): s is Schedule => !!s)
  let picked = all[0]
  if (all.length > 1) {
    const i = await iii.ui.actionMenu(null, {
      title: 'They start together',
      actions: all.map((s) => ({ label: nameOf(s), icon: 'clock' })),
    })
    picked = all[i]
  }
  if (!picked) return
  if (menu) await scheduleMenu(picked, null)
  else open(picked)
}

/** A time before the next run that somebody asked to skip. The way back is here when the next run is of another. */
function Skipped(props: { schedule: Schedule; skip: Skip; undo: boolean }) {
  const day = () => (daysAway(clock(), props.skip.at, now()) ? `${dayText(clock(), props.skip.at)} · ` : '')
  return (
    <ListRow
      testTag={`skipped:${props.schedule.id}`}
      time={props.skip.at}
      timeTone="muted"
      zone={clock().timezone}
      title={nameOf(props.schedule)}
      subtitle={day() + skippedText(props.skip.by)}
      onPress={() => open(props.schedule)}
      onLongPress={() => void scheduleMenu(props.schedule, null)}
      trailing={
        <Show when={props.undo}>
          <SkipButton schedule={props.schedule} testTag={`undo:${props.schedule.id}`} />
        </Show>
      }
    />
  )
}

/** The digits of the next run: they are the page. */
const DIGITS = { compact: 72, wide: 96 }

/** The next run, counted down by the host, with what it waited and what it does. */
export function NextRun(props: { next: Next }) {
  const s = () => props.next.schedule
  const hue = () => hues().get(s().id)
  return (
    <Column gap={10} testTag="next-run">
      <Row align="center" justify="spaceBetween" gap={12}>
        <Text role="micro" tone="muted">
          NEXT RUN
        </Text>
        <Moment at={props.next.at} clock={clock()} tone="muted" end />
      </Row>
      <Countdown
        testTag="next-left"
        kind="digits"
        until={props.next.at}
        role="display"
        size={isWide() ? DIGITS.wide : DIGITS.compact}
      />
      <Countdown testTag="next-bar" kind="bar" from={props.next.from} until={props.next.at} hue={hue()} />
      <Row testTag="next-open" gap={12} align="center" padding={[4, 0, 0, 0]}>
        <Column weight={1} gap={2}>
          <Text
            testTag="next-name"
            role="heading"
            maxLines={2}
            onPress={() => open(s())}
            onLongPress={() => void scheduleMenu(s(), null)}
          >
            {nameOf(s())}
          </Text>
          <Text role="small" tone="muted" maxLines={2} onPress={() => open(s())}>
            {detailOf(s(), clock(), now())}
          </Text>
        </Column>
        <SkipButton schedule={s()} testTag="next-skip" large />
        <Button
          testTag="next-run-now"
          kind="primary"
          icon="circle-play"
          a11yLabel={`Run ${nameOf(s())} now`}
          visible={!!s().saved}
          enabled={canSave()}
          loading={isStarting(s().id)}
          onPress={() => void runNow(s())}
        />
      </Row>
      <Text role="small" tone="warning" testTag="next-with" visible={props.next.others.length > 0}>
        {`Together with ${withText(props.next.others)}`}
      </Text>
    </Column>
  )
}

/** A schedule that fires every few seconds: its starts per minute, going on. */
function LiveRow(props: { schedule: Schedule; window: Window }) {
  const [beat, setBeat] = createSignal(Date.now())
  // As often as it fires, and no more than every five seconds: the only timer of the app.
  createEffect(() => {
    const every = Math.max(props.window.fires.get(props.schedule.id)?.band?.everyMs ?? MINUTE, 5 * SECOND)
    const timer = setInterval(() => setBeat(Date.now()), Math.min(every, MINUTE))
    onCleanup(() => clearInterval(timer))
  })
  const live = createMemo(() => liveBars(props.schedule, props.window, beat()))
  return (
    <Card
      testTag={`live:${props.schedule.id}`}
      onPress={() => open(props.schedule)}
      onLongPress={() => void scheduleMenu(props.schedule, null)}
    >
      <Row gap={12} align="center">
        <Column weight={1} gap={2}>
          <Text role="strong" maxLines={1}>
            {nameOf(props.schedule)}
          </Text>
          <Text role="small" tone="muted" maxLines={2}>
            {`${cadenceOf(props.schedule, clock(), now())} · ${grouped(props.schedule.perDay)} a day`}
          </Text>
        </Column>
        <Chart
          testTag={`live-bars:${props.schedule.id}`}
          a11yLabel={`Starts per minute, the last ${LIVE_MINUTES} minutes`}
          kind="bar"
          width={132}
          height={32}
          series={live().counts}
          tones={live().tones}
          live={{ at: live().at, every: MINUTE }}
        />
      </Row>
    </Card>
  )
}

/** What one failure says: which run, and when. */
const failedText = (f: Failure) =>
  `${nameOf(f.schedule)} failed ${f.times > 1 ? `${f.times} times, last ` : ''}at ${stamp(clock(), f.at, now())}`

/** The names of the schedules that failed: two, then how many more. */
export function failedNames(list: readonly Failure[]): string {
  const names = list.map((f) => nameOf(f.schedule))
  if (names.length <= 2) return `${names.join(' and ')} failed`
  return `${names[0]}, ${names[1]} and ${names.length - 2} more failed`
}

/**
 * The runs that went wrong and nobody opened, in one line over the next run:
 * it opens the one, or asks which of them.
 */
function Failures(props: { window: Window }) {
  useReasons()
  const list = createMemo(() => {
    const l = listing()
    return l ? failures(l, props.window, seen(), now()) : []
  })
  const reason = (f: Failure) => {
    const { last, lastFailed } = f.schedule.saved ?? {}
    return [lastFailed, last].find((run) => run?.id === f.runId)?.error ?? null
  }
  const one = () => (list().length === 1 ? list()[0] : null)
  const press = async () => {
    const all = list()
    let picked = all[0]
    if (all.length > 1) {
      const i = await iii.ui.actionMenu(null, {
        title: 'They failed',
        actions: all.map((f) => ({ label: failedText(f), icon: 'circle-alert' })),
      })
      picked = all[i]
    }
    if (picked) open(picked.schedule, picked.runId)
  }
  return (
    <Show when={list().length}>
      <Card tone="danger" testTag="failures" onPress={() => void press()}>
        <Row gap={8} align="center">
          <Icon name="circle-alert" tone="danger" />
          <Text role="strong" maxLines={1}>
            {one() ? failedText(one() as Failure) : failedNames(list())}
          </Text>
          <Text role="small" tone="secondary" maxLines={1} weight={1} visible={!!(one() && reason(one() as Failure))}>
            {(one() && reason(one() as Failure)) ?? ''}
          </Text>
        </Row>
      </Card>
    </Show>
  )
}
