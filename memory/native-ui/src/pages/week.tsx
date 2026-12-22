/**
 * What it learnt (M11 B): a bar a day for two weeks, what came up and what
 * was dropped down, and the memories of the day, one at a time.
 */

import {
  Card,
  Chart,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Diff,
  Divider,
  EmptyState,
  For,
  Icon,
  iii,
  Page,
  Row,
  Scroll,
  Show,
  Text,
} from '@iii-dev/native-ui'
import { bringBack } from '../actions'
import type { Entry, Memory } from '../model/api'
import { keyOf } from '../model/api'
import { clockTime, count, DAY, parts, SECOND, WEEKDAYS } from '../model/time'
import { day } from '../model/words'
import { journal, memories, memory, moment, place, ready, useGone } from '../store'
import { useQuestions } from '../tidying'
import { Busy, Notice, Open, type Opened, openPage, screen, useOpened, Waiting } from '../ui'
import { actions } from './book'

/** What came in the place of another within this long is that one's new words, not something learnt (the worker's rule). */
const SAME = 60 * SECOND

export interface Line extends Entry {
  key: string
  /** `<kind> <key>`: a memory can be learnt and dropped on one day. */
  row: string
}

/** What was learnt and dropped on a day, newest first. */
export function linesOf(entries: readonly Entry[], start: number, end: number): Line[] {
  const inside = entries.filter((e) => e.at >= start && e.at < end)
  const replaced = new Map(
    entries.flatMap((e) => (e.kind === 'replaced' && e.into ? [[keyOf(e.bank, e.into), e.at] as const] : [])),
  )
  return inside.flatMap((e) => {
    const key = keyOf(e.bank, e.id)
    const line = { ...e, key, row: `${e.kind} ${key}` }
    if (e.kind === 'learnt') return Math.abs((replaced.get(key) ?? 0) - e.at) <= SAME ? [] : [line]
    return e.kind === 'replaced' || e.kind === 'forgotten' ? [line] : []
  })
}

/** The day picked, by where it starts; the last one while none is. */
export function useDays() {
  const [picked, setPicked] = createSignal<number | null>(null)
  const days = () => journal()?.days ?? []
  const at = createMemo(() => {
    const i = days().findIndex((d) => d.start === picked())
    return i < 0 ? days().length - 1 : i
  })
  const chosen = () => days()[at()] ?? null
  const lines = createMemo(() => {
    const d = chosen()
    if (!d) return []
    return linesOf(journal()?.entries ?? [], d.start, days()[at() + 1]?.start ?? d.start + DAY + 1)
  })
  return { days, at, chosen, lines, pick: (i: number) => setPicked(days()[i]?.start ?? null) }
}

export const WeekPage = screen(() => {
  const { count: asked, all } = useQuestions()
  return (
    <Page
      testTag="week"
      title="What it learnt"
      subtitle={ready() ? count(memories().length, 'memory', 'memories') : null}
      actions={actions()}
      top={<Notice />}
    >
      <Show when={ready()} fallback={<Waiting />}>
        <Scroll weight={1} testTag="week-body">
          <Column padding={[14, 16, 0, 16]} visible={asked() > 0}>
            <Card tone="warning" testTag="look" onPress={() => void iii.nav.push('tidy')}>
              <Row gap={10} align="center">
                <Icon name="circle-question-mark" size={18} tone="warning" />
                <Column weight={1}>
                  <Text role="strong" maxLines={1} text={all()[0]?.title ?? ''} />
                  <Text role="small" tone="muted" visible={asked() > 1} text={`and ${asked() - 1} more to look at`} />
                </Column>
                <Icon name="chevron-right" />
              </Row>
            </Card>
          </Column>
          <Days />
        </Scroll>
      </Show>
    </Page>
  )
})

/** The two weeks, and what the day picked taught. */
export function Days(props: { aside?: (m: Memory) => void }) {
  const { days, at, chosen, lines, pick } = useDays()
  const [rights, setRights] = createSignal<ReadonlySet<string>>(new Set())
  const learnt = () => lines().filter((l) => l.kind === 'learnt')
  const live = () => learnt().filter((l) => memory(l.key))

  // One at a time: the first of the day is open, and an answer opens the next.
  const opened = useOpened('', (m, right) => {
    const all = live()
    const i = all.findIndex((l) => memory(l.key)?.key === m.key)
    if (right) setRights((r) => new Set(r).add(m.key))
    const next = [...all.slice(i + 1), ...all.slice(0, Math.max(0, i))].map((l) => memory(l.key))
    const todo = next.find((n) => n && n.key !== m.key && !rights().has(n.key))
    if (todo) opened.show(todo)
    else opened.close()
  })
  createEffect((before: number | undefined) => {
    const start = chosen()?.start
    if (start === before) return start
    const first = live()[0]
    const m = first && memory(first.key)
    if (m && !props.aside) opened.show(m)
    else opened.close()
    return start
  }, undefined)

  const named = () => (chosen() ? day(moment(), chosen()?.start ?? 0) : '')
  const head = () => (['today', 'yesterday'].includes(named()) ? `learnt ${named()}` : `learnt on ${named()}`)
  const tail = () => {
    const dropped = chosen()?.dropped ?? 0
    const week = days()
      .slice(-7)
      .reduce((n, d) => n + d.learnt, 0)
    return [dropped ? `${dropped} dropped or replaced` : '', `${week} in the last 7 days`].filter(Boolean).join(' · ')
  }
  const label = (start: number) => {
    const p = parts(moment().clock, start)
    return `${WEEKDAYS[p.weekday]} ${p.day}`
  }
  return (
    <Column testTag="days">
      <Row gap={12} align="center" padding={[16, 16, 12, 16]}>
        <Text role="display" testTag="learnt" text={String(chosen()?.learnt ?? 0)} />
        <Column weight={1}>
          <Text role="strong" text={head()} />
          <Text role="small" tone="muted" testTag="tail" text={tail()} />
        </Column>
      </Row>
      <Column padding={[0, 14, 12, 14]}>
        <Chart
          testTag="bars"
          kind="bar"
          stack="opposed"
          height={150}
          axes
          a11yLabel="Learnt and dropped a day, the last 14 days"
          series={[days().map((d) => d.learnt), days().map((d) => d.dropped)]}
          tones={['success', 'faint']}
          legend={['Learnt', 'Dropped or replaced']}
          labels={days().map((d) => label(d.start))}
          selected={at()}
          onSelect={pick}
        />
      </Column>
      <Divider />
      <For each={lines().map((l) => l.row)}>
        {(row) => <DayRow row={row} lines={lines()} opened={opened} right={rights()} aside={props.aside} />}
      </For>
      <Show when={!lines().length}>
        <EmptyState
          testTag="nothing"
          icon="calendar"
          title="Nothing that day"
          description="No chat taught it anything."
        />
      </Show>
      <Column height={20} />
    </Column>
  )
}

function DayRow(props: {
  row: string
  lines: readonly Line[]
  opened: Opened
  right: ReadonlySet<string>
  /** Wide: the memory opens beside the days, not under its row. */
  aside?: (m: Memory) => void
}) {
  const line = createMemo<Line | null>((last) => props.lines.find((l) => l.row === props.row) ?? last, null)
  return (
    <Show when={line()}>
      {(line) => (
        <Show when={line().kind === 'learnt'} fallback={<Dropped line={line()} />}>
          <Learnt line={line()} opened={props.opened} right={props.right.has(line().key)} aside={props.aside} />
        </Show>
      )}
    </Show>
  )
}

function At(props: { at: number; muted?: boolean }) {
  return (
    <Text
      role="codeSmall"
      width={44}
      tone={props.muted ? 'muted' : 'default'}
      text={clockTime(moment().clock, props.at)}
    />
  )
}

function Learnt(props: { line: Line; opened: Opened; right: boolean; aside?: (m: Memory) => void }) {
  const m = () => memory(props.line.key)
  const tap = () => {
    const now = m()
    if (!now) openPage(props.line)
    else if (props.aside) props.aside(now)
    else props.opened.toggle(now)
  }
  const meta = () => {
    const now = m()
    const name = place(now?.bank ?? props.line.bank).name
    if (!now) return `${name} · not told any more`
    return `${name} · ${now.agent ? 'an agent’s note' : now.title ? `“${now.title}”` : 'from what you said'}`
  }
  return (
    <Column testTag={`day:${props.line.key}`}>
      <Row gap={12} align="start" padding={[12, 16]}>
        <At at={props.line.at} muted={!m()} />
        <Column weight={1} gap={2}>
          <Text testTag={`text:${props.line.key}`} role="strong" tone={m() ? 'default' : 'muted'} onPress={tap}>
            {m()?.text ?? props.line.text}
          </Text>
          <Text role="small" tone="muted" maxLines={1} onPress={tap}>
            {meta()}
          </Text>
          <Show when={props.opened.is(m()) && m()}>
            {(now) => <Open memory={now()} opened={props.opened} all={() => openPage(now())} />}
          </Show>
        </Column>
        <Show when={props.right}>
          <Icon name="check" size={18} tone="success" a11yLabel="You said it is right" />
        </Show>
      </Row>
      <Divider />
    </Column>
  )
}

/** What stopped being told: forgotten, or newer words took its place. */
function Dropped(props: { line: Line }) {
  const line = () => props.line
  const now = () => (line().into ? memory(keyOf(line().bank, line().into ?? '')) : null)
  const back = () => memory(line().key) !== null
  const gone = useGone(() => (line().kind === 'forgotten' && !back() ? [line().bank] : []))
  /** It is still on disk, and nothing says the same now. */
  const can = () => !back() && (gone() ?? []).some((m) => m.key === line().key && m.into === null)
  const meta = () => {
    const name = place(line().bank).name
    if (line().kind === 'replaced') {
      const title = now()?.title
      return `${name} · new words${title ? `, from “${title}”` : ''}`
    }
    if (back()) return `${name} · forgotten, and back`
    return `${name} · ${line().by === 'nightly' ? 'dropped in the nightly tidy-up' : 'forgotten'}`
  }
  return (
    <Column testTag={`dropped:${line().key}`}>
      <Row gap={12} align="start" padding={[12, 16]}>
        <At at={line().at} muted />
        <Column weight={1} gap={2}>
          <Show
            when={now()}
            fallback={
              <Text tone="muted" onPress={() => openPage(line())}>
                {line().text}
              </Text>
            }
          >
            {(after) => <Diff kind="words" before={line().text} after={after().text} />}
          </Show>
          <Text role="small" tone="muted">
            {meta()}
          </Text>
        </Column>
        <Busy
          testTag={`back:${line().key}`}
          kind="outline"
          visible={can()}
          act={() => bringBack(line().bank, line().id)}
        >
          Bring back
        </Busy>
      </Row>
      <Divider />
    </Column>
  )
}
