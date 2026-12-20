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
  IconButton,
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
import { canSave, clock, hues, listing, load, now, schedule, seen, useReasons, useWindow } from '../store'
import { Moment, SkipButton, Waiting } from '../ui'

/** More failures than this are a count until asked for. */
const FAILURES = 3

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
          <Column gap={16} padding={[16, 16, 4, 16]}>
            <Failures window={window() as Window} />
            <Show when={view()?.next}>{(next: Accessor<Next>) => <NextRun next={next()} />}</Show>
            <Show when={view()?.skipped.length}>
              <Column testTag="skipped">
                <For each={view()?.skipped ?? []}>
                  {(s) => <Skipped {...s} undo={s.schedule.id !== view()?.next?.schedule.id} />}
                </For>
              </Column>
            </Show>
            <For each={view()?.live ?? []}>{(s) => <LiveRow schedule={s} window={window() as Window} />}</For>
          </Column>
        }
        templates={[
          (row) => (
            <Row gap={12} padding={[20, 16, 6, 16]} align="center">
              <Text role="micro" tone="muted" weight={1} text={row.title} />
              <Text role="small" tone="muted" maxLines={1} text={row.detail} />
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

/** The next run, counted down by the host, with what it waited and what it does. */
export function NextRun(props: { next: Next }) {
  const s = () => props.next.schedule
  const hue = () => hues().get(s().id)
  return (
    <Column gap={10} testTag="next-run">
      <Row align="center">
        <Text role="micro" tone="muted" weight={1}>
          NEXT RUN
        </Text>
        <Moment at={props.next.at} clock={clock()} tone="muted" />
      </Row>
      <Countdown testTag="next-left" kind="digits" until={props.next.at} role="display" />
      <Countdown testTag="next-bar" kind="bar" from={props.next.from} until={props.next.at} hue={hue()} />
      <ListRow
        testTag="next-open"
        title={nameOf(s())}
        subtitle={detailOf(s(), clock(), now())}
        onPress={() => open(s())}
        onLongPress={() => void scheduleMenu(s(), null)}
        trailing={
          <Row gap={8}>
            <SkipButton schedule={s()} testTag="next-skip" />
            <IconButton
              testTag="next-run-now"
              icon="circle-play"
              label={`Run ${nameOf(s())} now`}
              size={48}
              visible={!!s().saved}
              enabled={canSave()}
              onPress={() => void runNow(s())}
            />
          </Row>
        }
      />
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

/** The runs that went wrong and nobody opened. */
function Failures(props: { window: Window }) {
  useReasons()
  const [all, setAll] = createSignal(false)
  const list = createMemo(() => {
    const l = listing()
    return l ? failures(l, props.window, seen(), now()) : []
  })
  const reason = (f: Failure) => {
    const last = f.schedule.saved?.last
    return last?.id === f.runId ? last.error : null
  }
  return (
    <Show when={list().length}>
      <Column gap={8} testTag="failures">
        <For each={all() ? list() : list().slice(0, FAILURES)}>
          {(f) => (
            <Card tone="danger" gap={4} testTag={`failure:${f.schedule.id}`} onPress={() => open(f.schedule, f.runId)}>
              <Row gap={8}>
                <Icon name="circle-alert" tone="danger" />
                <Text role="strong" weight={1}>
                  {`${nameOf(f.schedule)} failed ${f.times > 1 ? `${f.times} times, last ` : ''}at ${stamp(clock(), f.at, now())}`}
                </Text>
              </Row>
              <Text role="small" tone="secondary" maxLines={2} visible={!!reason(f)}>
                {reason(f) ?? ''}
              </Text>
            </Card>
          )}
        </For>
        <Button
          testTag="all-failures"
          kind="ghost"
          small
          visible={!all() && list().length > FAILURES}
          onPress={() => setAll(true)}
        >
          {`${list().length - FAILURES} more that failed`}
        </Button>
      </Column>
    </Show>
  )
}
