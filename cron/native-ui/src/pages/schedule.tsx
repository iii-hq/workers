/**
 * One schedule (C4): when it runs in words, its last runs as bars with the
 * one picked under them, the next three, and what it runs. The page, and the
 * column beside the tracks on a wide window, are the same view.
 */

import {
  type Accessor,
  Button,
  Card,
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  iii,
  type JsonObject,
  type NodeRef,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
  untrack,
  usePage,
} from '@iii-dev/native-ui'
import { canDelete, canSkip, pause, remove, resume, runNow } from '../actions'
import { type Preview, type Run, readPreview, readSchedule, type Schedule } from '../model/api'
import { momentOf, nextOf, skipOf } from '../model/fires'
import { keyOf } from '../model/hues'
import { barsOf, hoursOf, lastRunsText, lateText, slotsOf, storyOf } from '../model/runs'
import { dateText, daysAway, dayText, grouped, MINUTE, tookText, whenText } from '../model/time'
import {
  brokenText,
  cadenceOf,
  doesOf,
  isBad,
  isDense,
  isUntold,
  nameOf,
  noteOf,
  ownerOf,
  skippedText,
  stateOf,
  toneOf,
  why,
} from '../model/words'
import { canSave, clock, FN, hues, isStarting, listing, markSeen, now, read, schedule, toast, useRuns } from '../store'
import { barHue, Fact, notHereYet, originText, Section, SkipButton, Until, Waiting } from '../ui'

const copy = (text: string, said: string) => {
  iii.clipboard.writeText(text).then(
    () => toast(said),
    (e: unknown) => toast(`Couldn’t copy: ${why(e)}`, 'error'),
  )
}

export function SchedulePage(props: { params: JsonObject }) {
  const page = usePage()
  const id = String(props.params.id ?? '')
  // One in code gets a new id when its worker comes back: it is the same schedule still.
  const [key, setKey] = createSignal('')
  const found = createMemo(() => schedule(id) ?? listing()?.schedules.find((s) => keyOf(s) === key()))
  createEffect(() => {
    const s = schedule(id)
    if (s) setKey(keyOf(s))
  })
  let menuButton: NodeRef | undefined

  const menu = async (s: Schedule) => {
    const items: [string, string, () => unknown, boolean?][] = [
      ['Copy its id', 'copy', () => copy(s.id, 'Copied the id')],
    ]
    if (s.saved && canSave()) items.unshift(['Edit', 'pencil', () => iii.nav.push('new', { id: s.id })])
    if (canDelete(s)) {
      items.push([
        'Delete',
        'trash-2',
        async () => {
          if (await remove(s)) page.pop()
        },
        true,
      ])
    }
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      actions: items.map(([label, icon, , destructive]) => ({ label, icon, destructive })),
    })
    await items[choice]?.[2]()
  }

  return (
    <Page
      testTag="schedule"
      title={found() ? nameOf(found() as Schedule) : 'Schedule'}
      subtitle={found() ? `${stateOf(found() as Schedule)} · ${ownerOf(found() as Schedule)}` : null}
      actions={
        <IconButton
          testTag="schedule-menu"
          ref={(node) => {
            menuButton = node
          }}
          icon="ellipsis"
          label="More"
          enabled={!!found()}
          onPress={() => {
            const s = found()
            if (s) void menu(s)
          }}
        />
      }
      bottom={
        <Show when={found()?.saved}>
          <Buttons schedule={found() as Schedule} />
        </Show>
      }
    >
      <Show
        when={found()}
        fallback={
          <Show when={listing()} fallback={<Waiting what="the schedule" />}>
            <Show
              when={notHereYet()}
              fallback={
                <EmptyState
                  testTag="gone"
                  icon="clock"
                  title="This schedule is gone"
                  description="It was deleted, or the worker or the chat that made it went away."
                />
              }
            >
              {(why: Accessor<string>) => <EmptyState testTag="not-yet" icon="clock" title={why()} />}
            </Show>
          </Show>
        }
      >
        <Scroll weight={1}>
          <Show when={!found()?.broken} fallback={<Broken schedule={found() as Schedule} />}>
            <View schedule={found() as Schedule} run={typeof props.params.run === 'string' ? props.params.run : null} />
          </Show>
        </Scroll>
      </Show>
    </Page>
  )
}

/** The column beside the tracks: the same, with its name and its buttons in it. */
export function Beside(props: { schedule: Schedule; run: string | null; opened: boolean }) {
  return (
    <Column gap={16} padding={[16, 20]} testTag="beside">
      <Column gap={6}>
        <Row gap={8}>
          <StatusDot hue={hues().get(props.schedule.id)} tone="ink" />
          <Text role="small" tone="muted" weight={1} maxLines={1}>
            {`${ownerOf(props.schedule)} · ${stateOf(props.schedule)}`}
          </Text>
          <IconButton
            testTag="beside-open"
            icon="arrow-up-right"
            label="Open its page"
            size={28}
            onPress={() => void iii.nav.push('schedule', { id: props.schedule.id })}
          />
        </Row>
        <Text role="heading">{nameOf(props.schedule)}</Text>
      </Column>
      <Show when={props.schedule.saved}>
        <Buttons schedule={props.schedule} small />
      </Show>
      <Show when={!props.schedule.broken} fallback={<Broken schedule={props.schedule} compact />}>
        <View schedule={props.schedule} run={props.run} compact opened={props.opened} />
      </Show>
    </Column>
  )
}

/** What is stored for it is no schedule: why, and the way out. */
function Broken(props: { schedule: Schedule; compact?: boolean }) {
  const [raw, setRaw] = createSignal(false)
  const said = () => props.schedule.broken ?? ''
  return (
    <Column padding={props.compact ? 0 : 16}>
      <Card tone="danger" gap={8} testTag="broken">
        <Text role="strong">This schedule can’t run</Text>
        <Text tone="secondary">{brokenText(said()).long}</Text>
        <Text role="small" tone="muted">
          It stays as it is until it is deleted.
        </Text>
        <Show
          when={raw()}
          fallback={
            <Text testTag="broken-raw" role="small" tone="accent" onPress={() => setRaw(true)}>
              What the worker said
            </Text>
          }
        >
          <Text testTag="broken-said" role="codeSmall" tone="secondary" selectable>
            {said()}
          </Text>
        </Show>
      </Card>
    </Column>
  )
}

/** Pause and Run now; in the column, Run now first and Edit too. */
function Buttons(props: { schedule: Schedule; small?: boolean }) {
  const [busy, setBusy] = createSignal('')
  const go = async (what: string, act: () => Promise<unknown>) => {
    if (busy()) return
    setBusy(what)
    try {
      await act()
    } finally {
      setBusy('')
    }
  }
  const RunNow = () => (
    <Button
      testTag="run"
      kind="primary"
      icon="circle-play"
      weight={1}
      small={props.small}
      loading={busy() === 'run' || isStarting(props.schedule.id)}
      enabled={canSave()}
      onPress={() => void go('run', () => runNow(props.schedule))}
    >
      Run now
    </Button>
  )
  // At the bottom of its page Run now is at the end, under the thumb; in the column beside the tracks, first.
  return (
    <Row gap={8} padding={props.small ? 0 : [10, 16]}>
      <Show when={props.small}>
        <RunNow />
      </Show>
      <Show
        when={props.schedule.enabled}
        fallback={
          <Button
            testTag="resume"
            kind="outline"
            icon="play"
            weight={1}
            small={props.small}
            loading={busy() === 'resume'}
            enabled={canSave()}
            onPress={() => void go('resume', () => resume(props.schedule))}
          >
            Resume
          </Button>
        }
      >
        <Button
          testTag="pause"
          kind="outline"
          icon="pause"
          weight={1}
          small={props.small}
          loading={busy() === 'pause'}
          enabled={canSave()}
          onPress={() => void go('pause', () => pause(props.schedule))}
        >
          Pause
        </Button>
      </Show>
      <Show when={!props.small}>
        <RunNow />
      </Show>
      <Show when={props.small}>
        <Button
          testTag="edit"
          kind="outline"
          small
          enabled={canSave()}
          onPress={() => void iii.nav.push('new', { id: props.schedule.id })}
        >
          Edit
        </Button>
      </Show>
    </Row>
  )
}

function View(props: { schedule: Schedule; run: string | null; compact?: boolean; opened?: boolean }) {
  const s = () => props.schedule
  const words = () => {
    const { kind } = s().cadence
    const said = cadenceOf(s(), clock(), now())
    if (kind === 'custom') return 'On a cron expression'
    return kind === 'every' ? `${said}, all day` : said
  }
  return (
    <Column gap={props.compact ? 20 : 24} padding={props.compact ? 0 : 16}>
      <Column gap={6}>
        <Text role={props.compact ? 'body' : 'display'} testTag="words">
          {words()}
        </Text>
        <Row gap={6}>
          <Text role="code" tone="muted" testTag="expression" selectable weight={1}>
            {`${s().expression} · ${s().timezone}`}
          </Text>
          <IconButton
            testTag="copy-expression"
            icon="copy"
            label="Copy the expression"
            size={32}
            onPress={() => copy(s().expression, 'Copied the expression')}
          />
        </Row>
      </Column>
      <Show when={s().saved} fallback={<Sent schedule={s()} />}>
        <Show when={isDense(s())} fallback={<History {...props} />}>
          <ByHour schedule={s()} opened={props.opened} />
        </Show>
      </Show>
      <NextThree schedule={s()} compact={props.compact} />
      <What schedule={s()} compact={props.compact} />
    </Column>
  )
}

/** One in code or of a chat: the worker sends the tick and nobody says how it went. */
function Sent(props: { schedule: Schedule }) {
  const s = () => props.schedule
  return (
    <Section title="RUNS" testTag="sent">
      <Text>
        {s().fires
          ? `Fired ${grouped(s().fires)} ${s().fires === 1 ? 'time' : 'times'} since ${dateText(clock(), s().since, now())}.`
          : 'It has not fired since it was set.'}
      </Text>
      <Text role="small" tone="muted">
        {`Cron only sends the tick: how each run went, ${
          s().origin === 'chat' ? 'the chat' : s().owner.name ? `the ${s().owner.name} worker` : 'its worker'
        } knows. ${originText(s())}`}
      </Text>
    </Section>
  )
}

/** The runs as bars, and the one picked. */
function History(props: { schedule: Schedule; run: string | null; compact?: boolean; opened?: boolean }) {
  const shown = () => (props.compact ? 24 : 48)
  const { runs, error } = useRuns(() => props.schedule.id, 60)
  const [picked, setPicked] = createSignal<string | null>(null)
  createEffect(() => setPicked(props.run))
  const bars = createMemo(() => {
    const answer = runs()
    return answer && barsOf(answer, shown(), clock(), now())
  })
  /** The run under the bars: the one picked, else the latest that went wrong, else the last. */
  const index = createMemo(() => {
    const b = bars()
    if (!b?.runs.length) return -1
    const at = b.runs.findIndex((r) => r.id === picked() || String(r.scheduledAt) === picked())
    if (at >= 0) return at
    for (let i = b.runs.length - 1; i >= 0; i--) if (isBad(b.runs[i].status)) return i
    return b.runs.length - 1
  })
  const running = () => runs()?.runs.find((r) => r.status === 'running')
  const slots = createMemo(() => {
    const b = bars()
    return b && slotsOf(b, shown())
  })

  // Seen once it is opened by hand: the departures stop showing it on top.
  createEffect(() => {
    const b = bars()
    if (!b || props.opened === false) return
    const bad = b.runs.filter((r) => isBad(r.status))
    const last = bad[bad.length - 1]
    if (last) markSeen(props.schedule.id, last.scheduledAt ?? last.startedAt ?? 0)
  })

  return (
    <Section
      title={lastRunsText(bars()?.runs.length ?? 0)}
      aside={bars()?.runs.length ? bars()?.passed : null}
      testTag="history"
    >
      <Show when={running()}>
        <Row gap={8} testTag="running">
          <Spinner size={14} />
          <Text role="small" tone="secondary">
            Running for
          </Text>
          <Timestamp at={running()?.startedAt ?? null} style="elapsed" role="codeSmall" />
        </Row>
      </Show>
      <Show
        when={bars()}
        fallback={
          <Show when={error()} fallback={<Spinner padding={16} />}>
            <Text testTag="runs-error" tone="danger" role="small">
              {`Couldn’t read its runs: ${error()}`}
            </Text>
          </Show>
        }
      >
        <Show
          when={bars()?.runs.length}
          fallback={
            <Text tone="muted" testTag="no-runs">
              {running() ? 'Its first run.' : 'It has not run yet.'}
            </Text>
          }
        >
          <Chart
            testTag="bars"
            kind="bar"
            height={props.compact ? 64 : 120}
            series={slots()?.series ?? []}
            tones={slots()?.tones ?? []}
            labels={slots()?.labels ?? []}
            axes
            hues={[barHue(hues().get(props.schedule.id))]}
            min={0}
            max={bars()?.max}
            unit="s"
            selected={index() + (slots()?.offset ?? 0)}
            onSelect={(i: number) => setPicked(bars()?.runs[i - (slots()?.offset ?? 0)]?.id ?? null)}
          />
          <Show when={props.compact}>
            <Row>
              <Text role="small" tone="muted" weight={1}>
                {bars()?.usual ? `Usually ${tookText(bars()?.usual ?? 0)}` : ''}
              </Text>
              <Text role="small" tone="muted">
                {lateText(bars()?.late ?? null) ?? ''}
              </Text>
            </Row>
          </Show>
          <Show when={index() >= 0}>
            <RunCard
              schedule={props.schedule}
              bars={bars() as NonNullable<ReturnType<typeof bars>>}
              index={index()}
              narrow={props.compact}
            />
          </Show>
        </Show>
      </Show>
    </Section>
  )
}

/** The page's width, in dp, under which a run's state goes on a line of its own. */
const NARROW = 400

function RunCard(props: { schedule: Schedule; bars: ReturnType<typeof barsOf>; index: number; narrow?: boolean }) {
  const run = () => props.bars.runs[props.index]
  const story = () => storyOf(props.bars, props.index, clock())
  const bad = () => isBad(run().status)
  const at = () => run().scheduledAt ?? run().startedAt ?? 0
  const tone = () => (props.bars.tones[props.index] === 'warning' ? 'warning' : toneOf(run().status))
  const Time = () => (
    <Show
      when={daysAway(clock(), at(), now()) === 0}
      fallback={<Text role="strong">{whenText(clock(), at(), now())}</Text>}
    >
      <Timestamp at={at()} style="time" role="code" />
    </Show>
  )
  const Went = () => (
    <Text testTag="run-went" tone={tone()} weight={1}>
      {story().title}
    </Text>
  )
  const Took = () => (
    <Text role="code" testTag="run-took" visible={run().tookMs !== null}>
      {tookText(run().tookMs ?? 0)}
    </Text>
  )
  // Narrower than this, "Yesterday at 09:10" and the time it took leave the state too little room: it goes under.
  const narrow = () => props.narrow || (iii.env.width > 0 && iii.env.width < NARROW)
  return (
    <Card testTag="run-card" tone={bad() ? 'danger' : 'default'} gap={8}>
      <Show
        when={narrow()}
        fallback={
          <Row gap={10} testTag="run-head">
            <Time />
            <Went />
            <Took />
          </Row>
        }
      >
        <Column gap={2}>
          <Row testTag="run-head">
            <Time />
          </Row>
          <Row gap={10} testTag="run-line">
            <Went />
            <Took />
          </Row>
        </Column>
      </Show>
      <Text testTag="run-note" tone="secondary" selectable maxLines={8}>
        {story().note}
      </Text>
      <Row gap={8} visible={run().startedAt !== null}>
        <Button
          testTag="run-again"
          kind="outline"
          small
          icon="rotate-ccw"
          visible={bad()}
          enabled={canSave()}
          onPress={() => void runNow(props.schedule)}
        >
          Run again
        </Button>
        <Button testTag="copy-trace" kind="outline" small onPress={() => copy(run().id, 'Copied the trace id')}>
          Copy trace id
        </Button>
      </Row>
    </Card>
  )
}

/** One that fires more than once a minute keeps its hours, and the runs that went wrong. */
function ByHour(props: { schedule: Schedule; opened?: boolean }) {
  const { runs, error } = useRuns(() => props.schedule.id, 20)
  /** From the oldest hour kept, at most a day ago, to this one; an hour with no count is a gap. */
  const hours = createMemo(() => hoursOf(runs()?.hours ?? [], now(), 24))
  const failures = () => (runs()?.runs ?? []).filter((r) => isBad(r.status))
  /** The last one whose reason is known, while a later one's is being read. */
  const bad = () => failures().find((r) => !isUntold(r)) ?? failures()[0]
  createEffect(() => {
    const [last] = failures()
    if (last && props.opened !== false) markSeen(props.schedule.id, momentOf(last))
  })
  const failed = () => hours().reduce((n, h) => n + h.failed, 0)
  return (
    <Section
      title={hours().length === 1 ? 'LAST HOUR' : `LAST ${hours().length || ''} HOURS`.replace('  ', ' ')}
      aside={`${grouped(failed())} failed`}
      testTag="by-hour"
    >
      <Show
        when={hours().length}
        fallback={
          <Text tone={error() ? 'danger' : 'muted'}>
            {error() ? `Couldn’t read its runs: ${error()}` : 'It has not run yet.'}
          </Text>
        }
      >
        <Chart
          testTag="hours"
          kind="bar"
          height={96}
          series={hours().map((h) => (h.counted ? h.ok + h.failed : null))}
          tones={hours().map((h) => (h.failed ? 'danger' : null))}
          labels={hours().map((h) => whenText(clock(), h.from, now()))}
          hues={[barHue(hues().get(props.schedule.id))]}
        />
      </Show>
      <Show when={bad()}>
        <Card tone="danger" gap={6} testTag="last-bad">
          <Text role="strong">{`Failed at ${whenText(clock(), momentOf(bad() as Run), now()).replace(/^Today at /, '')}`}</Text>
          <Text tone="secondary" selectable maxLines={8}>
            {noteOf(bad() as Run, clock())}
          </Text>
        </Card>
      </Show>
    </Section>
  )
}

/** The next three fires, with what else starts then; the first may be one that somebody asked to skip. */
function NextThree(props: { schedule: Schedule; compact?: boolean }) {
  const s = () => props.schedule
  const [preview, setPreview] = createSignal<Preview | null>(null)
  // Asked again when the next one changes: it passed, or the schedule did.
  const ask = createMemo(() => {
    const at = nextOf(s(), undefined, now())
    return at === null || s().filtered ? null : `${s().id} ${s().expression} ${s().timezone} ${at}`
  })
  createEffect(() => {
    const asked = ask()
    if (asked === null) return setPreview(null)
    let live = true
    onCleanup(() => {
      live = false
    })
    const { id, expression, timezone } = s()
    read(FN.preview, { expression, timezone, count: 3, except: id }).then(
      (raw) => live && setPreview(readPreview(raw)),
      // The next run itself is known without it.
      () => live && setPreview(null),
    )
  })
  const skipped = createMemo(() => skipOf(s(), now()))
  const fires = createMemo(() => {
    const skip = skipped()
    const first = skip ? [skip.at] : []
    const at = nextOf(s(), undefined, now()) ?? s().nextAt
    if (at === null || !s().enabled) return first
    const saved = s().saved
    const left = saved?.maxFires ? Math.max(0, saved.maxFires - saved.fired) : 3
    const end = saved ? saved.expiresAt : s().endsAt
    const known = preview()?.fires.filter((t) => t >= at) ?? [at]
    const run = (known.length ? known : [at]).filter((t) => end === null || t < end).slice(0, left)
    return first.concat(run).slice(0, 3)
  })
  const isSkipped = (at: number) => at === skipped()?.at
  const tone = (at: number) => (isSkipped(at) ? 'muted' : 'default')
  const with_ = (at: number) => {
    const names = (preview()?.clashes ?? []).filter((c) => c.at === at).map((c) => c.name ?? 'another')
    return names.length ? `with ${names[0]}${names.length > 1 ? ` and ${names.length - 1} more` : ''}` : null
  }
  const day = (at: number) => (daysAway(clock(), at, now()) === 0 ? null : dayText(clock(), at))
  return (
    <Section title="NEXT" testTag="next">
      <Show
        when={fires().length}
        fallback={<Text tone="muted">{s().enabled ? 'Nothing left to run.' : `${stateOf(s())}: nothing runs.`}</Text>}
      >
        <Show
          when={!props.compact}
          fallback={
            <Column>
              <For each={fires()}>
                {(at) => (
                  <Column>
                    <Row gap={8} padding={[8, 0]}>
                      <Text role="small" tone="muted" visible={day(at) !== null}>
                        {day(at) ?? ''}
                      </Text>
                      <Timestamp at={at} style="time" role="code" tone={tone(at)} weight={1} />
                      <Show when={isSkipped(at)} fallback={<Until at={at} />}>
                        <Text role="small" tone="muted">
                          {skippedText(skipped()?.by ?? null)}
                        </Text>
                      </Show>
                    </Row>
                    <Divider />
                  </Column>
                )}
              </For>
            </Column>
          }
        >
          <Row gap={8} align="stretch">
            <For each={fires()}>
              {(at) => (
                <Card weight={1} gap={2}>
                  <Text role="small" tone="muted" visible={day(at) !== null}>
                    {day(at) ?? ''}
                  </Text>
                  <Timestamp at={at} style="time" role="code" tone={tone(at)} />
                  <Show when={isSkipped(at) || with_(at)} fallback={<Until at={at} />}>
                    <Text role="small" tone={isSkipped(at) ? 'muted' : 'warning'} maxLines={2}>
                      {isSkipped(at) ? skippedText(skipped()?.by ?? null) : (with_(at) ?? '')}
                    </Text>
                  </Show>
                </Card>
              )}
            </For>
          </Row>
        </Show>
      </Show>
      <Row visible={skipped() !== null || canSkip(s()) !== null}>
        <SkipButton schedule={s()} testTag="skip-next" whole />
      </Row>
    </Section>
  )
}

/** What a fire does, and the rules around it. */
function What(props: { schedule: Schedule; compact?: boolean }) {
  const s = () => props.schedule
  // The listing leaves out what it is called with and what the agent is told.
  const [full, setFull] = createSignal<Schedule | null>(null)
  const wanted = createMemo(() => (s().saved && !props.compact ? `${s().id} ${s().saved?.revision}` : null))
  createEffect(() => {
    if (wanted() === null) return
    const { id } = untrack(s)
    let live = true
    onCleanup(() => {
      live = false
    })
    read(FN.get, { id }).then(
      (raw) => live && setFull(readSchedule((raw as JsonObject)?.schedule)),
      () => undefined,
    )
  })
  // Of an earlier revision it may say what another one called.
  const isNow = (f: Schedule | null) => f?.id === s().id && (f.saved?.revision ?? 0) >= (s().saved?.revision ?? 0)
  const target = () => (isNow(full()) ? full()?.target : null) ?? s().target
  const input = () => {
    const t = target()
    if (t?.kind !== 'function' || t.input === undefined || t.input === null) return null
    const text = JSON.stringify(t.input, null, 2)
    return text === '{}' ? null : text
  }
  const told = () => {
    const t = target()
    return t?.kind === 'agent' ? t.prompt : null
  }
  /** When it stops: when it expires, or after so many runs that came at their time. */
  const ends = (): { name: string; value: string } | null => {
    const saved = s().saved
    if (!saved) return null
    const { maxFires: max, fired, expiresAt } = saved
    const runs = (n: number) => `${grouped(n)} ${n === 1 ? 'run' : 'runs'}`
    if (max && fired >= max) return { name: 'Ended', value: `After ${runs(max)}` }
    const out: string[] = []
    if (expiresAt !== null) out.push(whenText(clock(), expiresAt, now()))
    if (max) out.push(`after ${runs(max)}: ${grouped(max - fired)} left`)
    return out.length ? { name: 'Ends', value: out.join(', or ') } : null
  }
  const saved: Accessor<Schedule['saved']> = () => s().saved
  return (
    <Section title="WHAT RUNS" testTag="what">
      <Column>
        <Fact
          testTag="does"
          name={s().target?.kind === 'function' ? 'Function' : s().target?.kind === 'agent' ? 'Runs' : 'Notifies'}
          value={s().target?.kind === 'function' ? doesOf(s()) : doesOf(s()).replace(/^(runs|notifies) /, '')}
          mono={s().target?.kind === 'function'}
        />
        <Show when={told()}>
          <Fact testTag="prompt" name="Tells it" value={told() ?? ''} />
        </Show>
        <Show when={input()}>
          <Fact testTag="input" name="Input" value={input() ?? ''} mono />
        </Show>
        <Show when={saved() && !props.compact}>
          <Fact
            testTag="overlap"
            name="Overlap"
            value={
              saved()?.overlap === 'queue' ? 'One at a time, the rest wait' : 'One at a time, the rest are skipped'
            }
          />
          <Fact
            testTag="missed"
            name="If off"
            value={saved()?.missed === 'run_once' ? 'Runs once on return' : 'Skips what it missed'}
          />
          <Fact name="Gives up" value={`After ${tookText(saved()?.timeoutMs || 10 * MINUTE)}`} />
          <Fact
            testTag="fired"
            name="Fired"
            value={`${grouped(s().fires)} ${s().fires === 1 ? 'time' : 'times'} since ${dateText(clock(), s().since, now())}`}
          />
        </Show>
        <Show when={saved()?.checked}>
          <Fact testTag="checked" name="Allowed" value="The harness checks each run: an agent chose what it calls" />
        </Show>
        <Show when={ends()}>
          {(end: Accessor<{ name: string; value: string }>) => (
            <Fact testTag="ends" name={end().name} value={end().value} />
          )}
        </Show>
      </Column>
    </Section>
  )
}
