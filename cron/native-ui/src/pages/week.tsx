/**
 * The next seven days by hour (C7): what starts when, where two start in the
 * same second, and the longest stretch in which nothing does, for something
 * heavy. An hour opens under the grid, or beside it on a wide window.
 */

import {
  type Accessor,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  HeatGrid,
  iii,
  ListRow,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  StatusDot,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import { open, reschedule } from '../actions'
import { readPreview, type Schedule } from '../model/api'
import { expressionOf, moved, whenOf } from '../model/sentence'
import { WEEKDAYS } from '../model/time'
import { type Cell, cellOf, HOURS, offAtFirst, week, weekWindow } from '../model/week'
import { isFrequent, nameOf, why } from '../model/words'
import { canSave, clock, FN, hues, listing, now, read, toast, useWindow } from '../store'
import { isWide, Waiting, zoneLine } from '../ui'

/** Switches for this many schedules, those that start off among them; the ones past it stay on. */
const CHIPS = 40
/** How much later one of two that start together may start: the first of these that parts them from everything. */
const LATER = [10, 20, 40]
/** Times asked about at most, to find one. */
const TRIES = 6

export function WeekPage() {
  const { window, error } = useWindow(() => (listing() ? weekWindow(clock(), now()) : null), 200)
  /** What the person turned; the others are as they start. */
  const [turned, setTurned] = createSignal<ReadonlyMap<string, boolean>>(new Map())
  const [cell, setCell] = createSignal<readonly [number, number] | null>(null)

  /** Those with something to show in the week, in the listing's order. */
  const switches = createMemo(() => {
    const w = window()
    const all = (listing()?.schedules ?? []).filter((s) => {
      const f = w?.fires.get(s.id)
      return s.enabled && !!f && (f.at.length > 0 || f.band !== null)
    })
    if (all.length <= CHIPS) return all
    const first = new Set([...all.filter(isFrequent), ...all.filter((s) => !isFrequent(s))].slice(0, CHIPS))
    return all.filter((s) => first.has(s))
  })
  // Only what has a switch may be off.
  const off = createMemo(() => {
    const out = new Set(offAtFirst(switches()))
    for (const [id, on] of turned()) on ? out.delete(id) : out.add(id)
    return out
  })
  const view = createMemo(() => {
    const l = listing()
    const w = window()
    return l && w ? week(l, w, hues(), off(), now()) : null
  })
  // It opens at an hour that tells something: the grid scrolls to the one selected.
  createEffect(() => {
    const v = view()
    if (v && untrack(cell) === null) setCell([Math.floor(v.first / 24), v.first % 24])
  })
  const hour = createMemo((): Cell | null => {
    const at = cell()
    const l = listing()
    const w = window()
    const v = view()
    return at && l && w && v ? cellOf(v, w, l, hues(), at[0] * 24 + at[1], now()) : null
  })
  const turn = (s: Schedule) => setTurned((t) => new Map(t).set(s.id, off().has(s.id)))
  const quiet = () => {
    const q = view()?.quiet
    if (q) setCell([Math.floor(q.from / 24), q.from % 24])
  }

  const Grid = () => (
    <Column gap={14} padding={16} weight={isWide() ? 1 : undefined}>
      <Row gap={8} wrap testTag="switches">
        <For each={switches()}>
          {(s) => (
            <Chip
              testTag={`switch:${s.id}`}
              selected={!off().has(s.id)}
              hue={off().has(s.id) ? 'none' : hues().get(s.id)}
              onPress={() => turn(s)}
            >
              {nameOf(s)}
            </Chip>
          )}
        </For>
      </Row>
      <HeatGrid
        testTag="grid"
        weight={isWide() ? 1 : undefined}
        rows={view()?.rows ?? []}
        details={view()?.details ?? []}
        columns={HOURS}
        cells={view()?.cells ?? []}
        selected={cell()}
        onSelect={(r: number, c: number) => setCell([r, c])}
      />
      <Row gap={8} wrap>
        <StatusDot tone={view()?.quiet ? 'ok' : 'ink'} />
        <Text role="small" tone="muted" testTag="quiet">
          {view()?.quietText ?? ''}
        </Text>
        <Row gap={8} visible={(view()?.clashes.size ?? 0) > 0}>
          <StatusDot tone="warn" />
          <Text role="small" tone="muted">
            Two or more start together
          </Text>
        </Row>
      </Row>
    </Column>
  )

  const Panel = () => (
    <Column gap={14} padding={16} testTag="hour">
      <Show
        when={hour()}
        fallback={
          <Text tone="muted" testTag="no-hour">
            Tap an hour to see what starts in it.
          </Text>
        }
      >
        {(h: Accessor<Cell>) => (
          <>
            <Column gap={2}>
              <Text role="heading" testTag="hour-title">
                {h().title}
              </Text>
              <Text tone="muted" testTag="hour-runs">
                {h().subtitle}
              </Text>
            </Column>
            <Column>
              <For each={h().rows}>
                {(r) => (
                  <ListRow
                    testTag={r.skipped ? `hour:${r.id}:skipped` : `hour:${r.id}`}
                    time={r.at}
                    timeTone={r.skipped ? 'muted' : 'default'}
                    zone={clock().timezone}
                    hue={r.hue}
                    title={r.title}
                    subtitle={r.detail}
                    onPress={() => open({ id: r.id })}
                  />
                )}
              </For>
            </Column>
            <Together cell={h()} />
            <Button
              testTag="new-here"
              kind="primary"
              alignSelf="stretch"
              icon="plus"
              enabled={canSave()}
              onPress={() => void iii.nav.push('new', { days: [h().weekday], time: h().time })}
            >
              {`New schedule, ${WEEKDAYS[h().weekday]} ${h().time}`}
            </Button>
          </>
        )}
      </Show>
      <Button testTag="go-quiet" kind="outline" alignSelf="stretch" visible={!!view()?.quiet} onPress={quiet}>
        Go to the quiet stretch
      </Button>
    </Column>
  )

  return (
    <Page
      testTag="week"
      title="The week by hour"
      subtitle={listing() ? `The next 7 days · ${zoneLine(clock())}` : null}
    >
      <Show
        when={view()}
        fallback={
          <Show when={error()} fallback={<Waiting what="the week" />}>
            <EmptyState testTag="error" icon="calendar" title="Couldn’t read the week" description={error()} />
          </Show>
        }
      >
        <Show
          when={isWide()}
          fallback={
            <Scroll weight={1}>
              <Column>
                <Grid />
                <Divider />
                <Panel />
              </Column>
            </Scroll>
          }
        >
          <Row weight={1} align="stretch">
            <Grid />
            <Divider vertical />
            <Scroll width={300}>
              <Panel />
            </Scroll>
          </Row>
        </Show>
      </Show>
    </Page>
  )
}

/** Whether nothing else starts with `schedule` at the times of `expression`; it fails when the worker does not say. */
async function isFree(one: { schedule: Schedule; expression: string; timezone: string }): Promise<boolean> {
  const { expression, timezone, schedule } = one
  const answer = readPreview(await read(FN.preview, { expression, timezone, count: 1, except: schedule.id }))
  return !!answer?.fires.length && !answer.clashes.length
}

/** Two that start in the same second, and the one that can be moved away. */
function Together(props: { cell: Cell }) {
  /** The other times to ask about, the rarest one's first. */
  const others = () =>
    props.cell.together.flatMap((schedule) => {
      const { form, timezone } = whenOf(schedule, clock())
      return LATER.flatMap((minutes) => {
        const later = schedule.saved && moved(form, minutes)
        const written = later && expressionOf(later)
        return later && written && 'expression' in written
          ? [{ schedule, form: later, timezone, minutes, expression: written.expression }]
          : []
      })
    })
  const [movable, setMovable] = createSignal<ReturnType<typeof others>[number] | null>(null)
  const [said, setSaid] = createSignal('')
  const which = createMemo(() => props.cell.together.map((s) => `${s.id} ${s.saved?.revision}`).join('\n'))
  createEffect(() => {
    which()
    const all = untrack(others).slice(0, TRIES)
    let live = true
    onCleanup(() => {
      live = false
    })
    setMovable(null)
    setSaid(
      all.length
        ? 'Looking for a time when nothing else starts…'
        : 'Their times are set in the code of their workers, or too many to move at once.',
    )
    const look = async () => {
      for (const one of all) {
        const free = await isFree(one).catch(() => false)
        if (!live) return
        if (!free) continue
        setMovable(one)
        return setSaid(`Starting ${nameOf(one.schedule)} ${one.minutes} minutes later parts them, every time it runs.`)
      }
      if (all.length)
        setSaid('A few minutes later they would start with another one. Open one of them to choose its time.')
    }
    void look()
  })
  const [busy, setBusy] = createSignal(false)
  const move = async () => {
    const m = movable()
    if (!m || busy()) return
    setBusy(true)
    try {
      // Another one may start then by now.
      const free = await isFree(m)
      // They changed while it was asked: what to offer is being looked for again.
      if (movable() !== m) return
      if (!free) {
        setMovable(null)
        setSaid('That time is not free any more. Open one of them to choose its time.')
        return
      }
      await reschedule(m.schedule, m.form, m.timezone, `${nameOf(m.schedule)} starts ${m.minutes} minutes later`)
    } catch (e) {
      toast(`Couldn’t move ${nameOf(m.schedule)}: ${why(e)}`, 'error')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Show when={props.cell.together.length > 1}>
      <Card tone="warning" gap={8} testTag="clash">
        <Text role="strong">They start at the same second</Text>
        <Text role="small" tone="secondary">
          {said()}
        </Text>
        <Button
          testTag="move"
          kind="outline"
          small
          visible={!!movable()}
          enabled={canSave()}
          loading={busy()}
          onPress={() => void move()}
        >
          {`Move it by ${movable()?.minutes ?? LATER[0]} min`}
        </Button>
      </Card>
    </Show>
  )
}
