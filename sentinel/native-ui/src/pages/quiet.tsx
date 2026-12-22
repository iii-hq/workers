/**
 * Nothing needs a person (N12): for how long, whether it is watching at all,
 * what was closed lately, and what is silenced and how far from coming back.
 */

import {
  type Accessor,
  Button,
  Card,
  Column,
  createMemo,
  createSignal,
  Divider,
  For,
  Icon,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Progress,
  Row,
  Scroll,
  Sheet,
  Show,
  StatusDot,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { hearAgain, openProblem } from '../actions'
import type { Health } from '../model/api'
import { habitOf, hoursOf } from '../model/hours'
import { near, type Card as ProblemCard, quietSince, sawAll } from '../model/problems'
import { count, DAY, grouped, listText } from '../model/time'
import { atText, dayName, isBehind, missingText, silentLine, sinceText, UNREAD } from '../model/words'
import {
  cards,
  clock,
  gap,
  health,
  heardAll,
  here,
  hero,
  hueOf,
  isActing,
  load,
  month,
  now,
  reading,
  stopped,
  view,
  watch,
} from '../store'
import { digits, Many, Section, silentCount, Waiting, zoneLine } from '../ui'
import { AlsoOpen, idOf, silencedKnown } from './today'

/** `What it watches` and what is silenced, as a page of its own. */
export function QuietPage(props: { params: JsonObject }) {
  const subtitle = () => {
    const { older, unread } = silencedKnown()
    return `${older || unread ? '' : 'Still counted · '}${zoneLine(clock())}`
  }
  return (
    <Page testTag="quiet-page" title="Silenced" subtitle={reading() ? subtitle() : null}>
      <Show when={reading()} fallback={<Waiting what="the problems" />}>
        <Scroll weight={1} onRefresh={() => void load()}>
          <Column gap={20} padding={[16, 0, 32, 0]}>
            <Watching open={props.params.watches === true} />
            <Silenced />
            <Closed />
          </Column>
        </Scroll>
      </Show>
    </Page>
  )
}

/** Since when it is known that nothing a person hears of failed: the last error, or when it began to read them all. */
export const quietFrom = (last: ProblemCard | null): number | null => {
  const { on, since, lost } = watch()
  return on && since !== null ? Math.max(last?.problem.last ?? 0, since, lost ?? 0, heardAll()) : null
}

/** The first page while nothing needs a person. */
export function Quiet(props: { bare?: boolean }) {
  const last = createMemo(() => quietSince(cards()))
  const from = () => quietFrom(last())
  /** What failed last, of what is not silenced; when, unless the clock says it. */
  const lastText = () => {
    const c = last()
    if (!c) return cards().length ? 'What failed is silenced, or not worth a look.' : 'It has seen no error yet.'
    const p = c.problem
    const later = cards().some((o) => o.problem.last > p.last)
    const when = from() === p.last ? '' : `, ${atText(clock(), p.last, now())}`
    const what = from() === null ? 'error it knows of' : later ? 'error you hear of' : 'error'
    return `The last ${what} was “${p.title}” in ${p.worker}${when}.`
  }
  const off = () => watch().on === false
  return (
    <Column gap={20} padding={[16, 0, 32, 0]} testTag="quiet">
      <Column gap={2} padding={[0, 16]} testTag="quiet-for">
        <Show
          when={!off() && !view().restless.length && last() && from()}
          fallback={
            <>
              <Text role="display">{off() ? 'It is not watching' : hero().title}</Text>
              <Text tone="secondary">
                {off()
                  ? `What fails now is not read. ${lastText()}`
                  : view().restless.length
                    ? hero().line
                    : lastText()}
              </Text>
            </>
          }
        >
          {(since: Accessor<number>) => (
            <>
              <Row gap={12}>
                <Text role="micro" tone="muted" weight={1}>
                  QUIET FOR
                </Text>
                <Text role="codeSmall" tone="muted">
                  {`since ${sinceText(clock(), since(), now())}`}
                </Text>
              </Row>
              <Timestamp testTag="elapsed" at={here(since())} style="elapsed" role="display" size={digits()} />
              <Text role="large">{hero().title}</Text>
              <Text tone="secondary">{lastText()}</Text>
              <Text tone="secondary" testTag="quiet-gap" visible={!!gap(last()?.problem.last ?? 0)}>
                {gap(last()?.problem.last ?? 0) ?? ''}
              </Text>
            </>
          )}
        </Show>
        <Text tone="secondary" visible={!!reading()?.more && !view().restless.length}>
          {hero().line}
        </Text>
      </Column>
      <Watching />
      <Show when={!props.bare}>
        <AlsoOpen />
        <Closed />
        <Silenced />
      </Show>
    </Column>
  )
}

// ── Is it watching ──────────────────────────────────────────────────────────

/** Whether it reads, in a few words; `at` is since when it does not. */
export const watchingText = (h: Health, at: string | null): string =>
  at !== null
    ? `Not reading since ${at}`
    : h.on
      ? 'It is watching'
      : h.problem
        ? 'It is not watching: its configuration was refused'
        : 'It is not watching'
/** Since when it does not read, on the person's clock. */
export const stoppedAt = (): string | null => {
  const since = stopped()
  return since === null ? null : sinceText(clock(), since, now())
}
/** `412 failures read since it started, none lost`: none only when it counts them. */
export const readText = (h: Health): string => {
  const missing = missingText(h, clock(), now())
  const none = !missing.length && h.lost === 0 ? ['none lost'] : []
  return [`${count(h.read, 'failure')} read since it started`, ...missing, ...none].join(', ')
}

function Watching(props: { open?: boolean }) {
  const [open, setOpen] = createSignal(props.open ?? false)
  return (
    <Show when={health()}>
      {(h: Accessor<Health>) => (
        <Column padding={[0, 16]}>
          <Card testTag="watching" onPress={() => setOpen(true)}>
            <Row gap={12} align="center">
              <StatusDot tone={watch().on && !h().lost && !isBehind(h()) ? 'ok' : 'warn'} />
              <Column weight={1}>
                <Text role="strong">{watchingText(h(), stoppedAt())}</Text>
                <Text role="small" tone="secondary">
                  {readText(h())}
                </Text>
              </Column>
              <Icon name="chevron-right" size={16} tone="muted" />
            </Row>
          </Card>
          <Sheet testTag="watches" open={open()} title="What it watches" onDismiss={() => setOpen(false)}>
            <Watched health={h()} />
          </Sheet>
        </Column>
      )}
    </Show>
  )
}

/** In a sheet, which brings its own margins. */
function Watched(props: { health: Health }) {
  const Line = (line: { name: string; on?: boolean; value: string; what: string }) => (
    <Row gap={12} padding={[6, 0]}>
      <Text role="code" tone="muted" width={76}>
        {line.name}
      </Text>
      <Row gap={6} weight={1}>
        <Show when={line.on !== undefined}>
          <StatusDot tone={line.on ? 'ok' : 'warn'} />
        </Show>
        <Text>{line.value}</Text>
      </Row>
      <Text role="small" tone="muted">
        {line.what}
      </Text>
    </Row>
  )
  const h = () => props.health
  return (
    <Column gap={4} padding={[0, 0, 24, 0]} testTag="watched">
      <Text role="small" tone="muted" padding={[0, 0, 8, 0]}>
        {h().unread.length
          ? `Every worker of this engine that sends traces or logs, but for ${listText(h().unread)}.`
          : 'Every worker of this engine that sends traces or logs.'}
      </Text>
      <Line name="traces" on={h().traces} value={h().traces ? 'on' : 'off'} what="spans that failed" />
      <Line name="logs" on={h().logs} value={h().logs ? 'on' : 'off'} what="level ERROR" />
      <Line name="secrets" value={h().hidden ? `${grouped(h().hidden)} hidden` : 'none seen'} what="before saving" />
      <Line name="waiting" value={h().waiting ? grouped(h().waiting) : 'none'} what="still to read" />
      <Line
        name="lost"
        value={h().lost === null ? 'not counted' : h().lost ? grouped(h().lost ?? 0) : 'none'}
        what="gone, or too many at once"
      />
      <Column gap={12} padding={[16, 0, 0, 0]} testTag="repositories">
        <Text role="micro" tone="muted">
          CODE AN AGENT CAN READ
        </Text>
        <For
          each={h().repositories}
          fallback={
            <Text role="small" tone="muted">
              None is set in its configuration: an agent then reads the errors, not the code.
            </Text>
          }
        >
          {(r) => (
            <Row gap={12} align="center">
              <Icon name={r.exists ? 'folder-git-2' : 'folder-x'} size={20} tone={r.exists ? 'secondary' : 'warning'} />
              <Column weight={1}>
                <Text role="strong" maxLines={1}>
                  {r.id}
                </Text>
                <Text role="small" tone="secondary" visible={!r.exists || r.workers.length > 0}>
                  {r.exists ? listText(r.workers) : 'The folder is not on this machine'}
                </Text>
              </Column>
              <Text role="small" tone={r.exists ? 'muted' : 'warning'}>
                {r.exists ? 'found' : 'missing'}
              </Text>
            </Row>
          )}
        </For>
      </Column>
    </Column>
  )
}

// ── Closed lately ───────────────────────────────────────────────────────────

/** Closed since yesterday began: later than that, it is not news. */
const LATELY = 2 * DAY

function Closed() {
  const late = (c: ProblemCard) => (c.problem.closedAt ?? 0) > now() - LATELY
  const all = () => view().closed.filter(late)
  /** One that came back is not in this list any more: it is said of all that were closed, and only when it was read. */
  const noneBack = () =>
    !cards().some((c) => c.back && late(c)) && all().every((c) => sawAll(c.watch, c.problem.closedAt ?? 0))
  return (
    <Show when={all().length}>
      <Section testTag="closed" title="CLOSED LATELY" aside={noneBack() ? 'none came back' : null} rows>
        <Column>
          <Many of={all()} id={idOf} testTag="closed">
            {(c) => (
              <ListRow
                testTag={`closed:${c().problem.id}`}
                time={c().problem.closedAt}
                timeTone="muted"
                zone={clock().timezone}
                hue={hueOf(c().problem.worker)}
                title={c().problem.title}
                subtitle={closedLine(c())}
                chevron
                onPress={() => openProblem(c().problem.id)}
              />
            )}
          </Many>
        </Column>
      </Section>
    </Show>
  )
}

function closedLine(c: ProblemCard): string {
  const p = c.problem
  const day = p.closedAt === null ? '' : ` ${dayName(clock(), p.closedAt, now())}`
  if (c.ignored) return `Closed${day}, ${UNREAD}`
  if (p.untilVersion && p.closedAt !== null && p.last > p.closedAt)
    return `${p.worker} · still counted until a new version runs`
  const habit = habitOf(hoursOf(month(), p.id), clock())
  const on = habit && /, on (\w+)\.$/.exec(habit)?.[1]
  if (on) return `It comes on ${on}: the next one will tell`
  const none = p.closedAt !== null && p.last <= p.closedAt && sawAll(c.watch, p.closedAt) ? ', not one since' : ''
  return `Closed${day}${p.closedOn ? ` on ${p.closedOn}` : ''}${none}`
}

// ── Silenced ────────────────────────────────────────────────────────────────

/** `1, still counted · 2 of an ignored worker`. */
const silencedSaid = (): string | null => {
  const { heard, unread } = silencedKnown()
  return [heard ? `${heard}, still counted` : null, unread].filter(Boolean).join(' · ') || null
}

export function Silenced(_props: { bare?: boolean }) {
  const [open, setOpen] = createSignal('')
  return (
    <Section testTag="silenced-list" title="SILENCED" aside={silencedSaid()} rows>
      <Show
        when={view().silenced.length}
        fallback={
          <Text role="small" tone="muted" testTag="none-silenced" padding={[0, 16]}>
            Nothing is silenced. What you silence is kept here, and still counted.
          </Text>
        }
      >
        <Column>
          <Many of={view().silenced} id={idOf} still testTag="silenced">
            {(c) => (
              <SilentRow
                card={c()}
                open={open() === c().problem.id}
                onPress={() => setOpen(open() === c().problem.id ? '' : c().problem.id)}
              />
            )}
          </Many>
        </Column>
        <Text testTag="silenced-left" role="small" tone="muted" padding={[8, 16]} visible={!!reading()?.moreSilenced}>
          {`And ${count(reading()?.moreSilenced ?? 0, 'older one')}. Search finds them.`}
        </Text>
      </Show>
    </Section>
  )
}

function SilentRow(props: { card: ProblemCard; open: boolean; onPress: () => void }) {
  const p = () => props.card.problem
  const n = () => silentCount(props.card)
  const id = props.card.problem.id
  return (
    <Column>
      <ListRow
        testTag={`silent:${id}`}
        title={p().title}
        subtitle={silentLine(props.card)}
        selected={props.open}
        trailing={
          <Text role="code" tone={n().close ? 'warning' : 'muted'}>
            {n().text}
          </Text>
        }
        onPress={props.onPress}
      />
      <Show when={!props.card.ignored && p().rule?.kind === 'occurrences' && p().from}>
        <Column padding={[0, 16, 10, 16]}>
          <Progress testTag={`silent-bar:${id}`} value={near(p())} tone={n().close ? 'warning' : 'muted'} />
        </Column>
      </Show>
      <Show when={props.open}>
        <Row gap={8} padding={[4, 16, 12, 16]}>
          <Button
            testTag={`hear:${id}`}
            kind="outline"
            small
            loading={isActing(id)}
            enabled={iii.env.online}
            onPress={() => void hearAgain(p())}
          >
            Hear it again
          </Button>
          <Button testTag={`change:${id}`} kind="outline" small onPress={() => void iii.nav.push('silence', { id })}>
            Change
          </Button>
          <Button testTag={`see:${id}`} kind="ghost" small onPress={() => openProblem(id)}>
            See it
          </Button>
        </Row>
      </Show>
      <Divider />
    </Column>
  )
}
