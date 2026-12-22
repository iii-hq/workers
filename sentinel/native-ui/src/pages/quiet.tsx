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
import type { Health, Problem } from '../model/api'
import { habitOf, hoursOf } from '../model/hours'
import { near, type Card as ProblemCard, quietSince } from '../model/problems'
import { count, DAY, grouped, listText } from '../model/time'
import { dayName, silentLine, sinceText } from '../model/words'
import { cards, clock, health, hueOf, load, month, now, reading, view } from '../store'
import { digits, Section, silentCount, Waiting, zoneLine } from '../ui'

/** `What it watches` and what is silenced, as a page of its own. */
export function QuietPage(props: { params: JsonObject }) {
  return (
    <Page testTag="quiet-page" title="Silenced" subtitle={reading() ? `Still counted · ${zoneLine(clock())}` : null}>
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

/** The first page while nothing needs a person. */
export function Quiet(props: { bare?: boolean }) {
  const last = createMemo(() => quietSince(cards()))
  return (
    <Column gap={20} padding={[16, 0, 32, 0]} testTag="quiet">
      <Column gap={2} padding={[0, 16]} testTag="quiet-for">
        <Show
          when={last()}
          fallback={
            <>
              <Text role="display">Nothing needs you</Text>
              <Text tone="secondary">No worker has failed since it began to watch.</Text>
            </>
          }
        >
          {(c: Accessor<ProblemCard>) => (
            <>
              <Row gap={12}>
                <Text role="micro" tone="muted" weight={1}>
                  QUIET FOR
                </Text>
                <Text role="codeSmall" tone="muted">
                  {`since ${sinceText(clock(), c().problem.last, now())}`}
                </Text>
              </Row>
              <Timestamp testTag="elapsed" at={c().problem.last} style="elapsed" role="display" size={digits()} />
              <Text role="large">Nothing needs you</Text>
              <Text tone="secondary">{`The last error was “${c().problem.title}” in ${c().problem.worker}.`}</Text>
            </>
          )}
        </Show>
      </Column>
      <Watching />
      <Show when={!props.bare}>
        <Closed />
        <Silenced />
      </Show>
    </Column>
  )
}

// ── Is it watching ──────────────────────────────────────────────────────────

const watchingText = (h: Health): string =>
  h.on ? 'It is watching' : h.problem ? 'It is not watching: its configuration was refused' : 'It is not watching'

function Watching(props: { open?: boolean }) {
  const [open, setOpen] = createSignal(props.open ?? false)
  return (
    <Show when={health()}>
      {(h: Accessor<Health>) => (
        <Column padding={[0, 16]}>
          <Card testTag="watching" onPress={() => setOpen(true)}>
            <Row gap={12} align="center">
              <StatusDot tone={h().on ? 'ok' : 'warn'} />
              <Column weight={1}>
                <Text role="strong">{watchingText(h())}</Text>
                <Text role="small" tone="secondary">
                  {`${count(h().read, 'failure')} read since it started, ${h().lost ? `${grouped(h().lost)} lost` : 'none lost'}`}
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
      <Line name="lost" value={h().lost ? grouped(h().lost) : 'none'} what="gone before it read" />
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
  const all = () => view().closed.filter((c) => (c.problem.closedAt ?? 0) > now() - LATELY)
  return (
    <Show when={all().length}>
      <Section testTag="closed" title="CLOSED LATELY" aside="none came back" rows>
        <Column>
          <For each={all()}>
            {(c) => (
              <ListRow
                testTag={`closed:${c.problem.id}`}
                time={c.problem.closedAt}
                timeTone="muted"
                zone={clock().timezone}
                hue={hueOf(c.problem.worker)}
                title={c.problem.title}
                subtitle={closedLine(c.problem)}
                chevron
                onPress={() => openProblem(c.problem.id)}
              />
            )}
          </For>
        </Column>
      </Section>
    </Show>
  )
}

function closedLine(p: Problem): string {
  if (p.untilVersion && p.closedAt !== null && p.last > p.closedAt)
    return `${p.worker} · still counted until a new version runs`
  const habit = habitOf(hoursOf(month(), p.id), clock())
  const on = habit && /, on (\w+)\.$/.exec(habit)?.[1]
  if (on) return `It comes on ${on}: the next one will tell`
  const day = p.closedAt === null ? '' : ` ${dayName(clock(), p.closedAt, now())}`
  return p.closedOn ? `Closed${day} on ${p.closedOn}, not one since` : `Closed${day}, not one since`
}

// ── Silenced ────────────────────────────────────────────────────────────────

export function Silenced(_props: { bare?: boolean }) {
  const [open, setOpen] = createSignal('')
  return (
    <Section
      testTag="silenced-list"
      title="SILENCED"
      aside={view().silenced.length ? `${view().silenced.length}, still counted` : null}
      rows
    >
      <Show
        when={view().silenced.length}
        fallback={
          <Text role="small" tone="muted" testTag="none-silenced" padding={[0, 16]}>
            Nothing is silenced. What you silence is kept here, and still counted.
          </Text>
        }
      >
        <Column>
          <For each={view().silenced}>
            {(c) => (
              <SilentRow
                problem={c.problem}
                open={open() === c.problem.id}
                onPress={() => setOpen(open() === c.problem.id ? '' : c.problem.id)}
              />
            )}
          </For>
        </Column>
      </Show>
    </Section>
  )
}

function SilentRow(props: { problem: Problem; open: boolean; onPress: () => void }) {
  const n = () => silentCount(props.problem)
  const id = props.problem.id
  const [busy, setBusy] = createSignal(false)
  const hear = async () => {
    if (busy()) return
    setBusy(true)
    try {
      await hearAgain(props.problem)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Column>
      <ListRow
        testTag={`silent:${id}`}
        title={props.problem.title}
        subtitle={silentLine(props.problem)}
        selected={props.open}
        trailing={
          <Text role="code" tone={n().close ? 'warning' : 'muted'}>
            {n().text}
          </Text>
        }
        onPress={props.onPress}
      />
      <Show when={props.problem.rule?.kind === 'occurrences' && props.problem.from}>
        <Column padding={[0, 16, 10, 16]}>
          <Progress testTag={`silent-bar:${id}`} value={near(props.problem)} tone={n().close ? 'warning' : 'muted'} />
        </Column>
      </Show>
      <Show when={props.open}>
        <Row gap={8} padding={[4, 16, 12, 16]}>
          <Button
            testTag={`hear:${id}`}
            kind="outline"
            small
            loading={busy()}
            enabled={iii.env.online}
            onPress={() => void hear()}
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
