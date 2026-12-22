/**
 * What runs out (M16): each memory that ends as a lane of the days it is
 * told, and what to do with the one picked.
 */

import {
  Button,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timeline,
  type TimelineTrack,
} from '@iii-dev/native-ui'
import { forAWeek, forget, right } from '../actions'
import { type Memory, WEEK_TAG } from '../model/api'
import { DAY, HOUR, midnight, parts, WEEKDAY_NAMES } from '../model/time'
import { dayTime, left, namesWork, times, WEEK } from '../model/words'
import { clock, memories, moment, onTime, place, ready } from '../store'
import { Busy, Notice, openPage, useKept, Waiting } from '../ui'

/** One that ended longer ago than this is only in Find. */
const PAST = 7 * DAY
const SOON = 3.5 * DAY

/** The end of its days: a ticket that is closed (0) ends it before, and nobody says when. */
const last = (m: Memory): number => m.until || m.last + WEEK

/** What ends, the soonest first, and at the end what ended already. */
export const ending = (all: readonly Memory[], now: number): Memory[] =>
  all
    .filter((m) => m.until !== null && last(m) > now - PAST)
    .sort((a, b) => {
      const [x, y] = [a.until ?? 0, b.until ?? 0]
      return Number(x <= now) - Number(y <= now) || x - y
    })

/** The days it was told, and the ones it will be; `first`: it goes before the others, soon. */
export function lane(m: Memory, now: number, first = false): TimelineTrack {
  const until = m.until ?? 0
  // A closed ticket ends it at once: 0 is no day.
  const from = until ? until - WEEK : m.last
  const over = until <= now
  return {
    id: m.key,
    label: m.text,
    detail: left(until, moment()),
    hue: place(m.bank).hue,
    muted: over,
    detailTone: first ? 'warning' : undefined,
    marks: over
      ? [{ at: from, for: until ? WEEK : HOUR }]
      : [
          { at: from, for: now - from },
          // Drawn hollow for as long as it is to come: it begins a little after now.
          { at: now + HOUR, for: Math.max(HOUR, until - now - HOUR) },
        ],
  }
}

export function EndingPage(props: { params: JsonObject }) {
  const all = createMemo(() => ending(memories(), moment().now))
  const [key, setKey] = createSignal(
    typeof props.params.id === 'string' ? `${String(props.params.bank)}/${props.params.id}` : '',
  )
  const picked = () => all().find((m) => m.key === key()) ?? all()[0] ?? null
  const now = () => moment().now
  const head = () => {
    const soon = all().filter((m) => (m.until ?? 0) > now() && (m.until ?? 0) - now() < SOON)
    if (!soon.length) return 'Nothing goes in the next days'
    const last = parts(clock(), soon[soon.length - 1].until ?? 0)
    return `${soon.length} ${soon.length === 1 ? 'goes' : 'go'} by ${WEEKDAY_NAMES[last.weekday]}`
  }
  const start = () => {
    const first = Math.min(now(), ...all().map((m) => (m.until ? m.until - WEEK : now())))
    return midnight(clock(), Math.max(first, now() - 2 * WEEK))
  }
  const end = () => midnight(clock(), Math.max(now(), ...all().map((m) => m.until ?? 0)), 1)
  return (
    <Page
      testTag="ending-page"
      title="What runs out"
      subtitle="7 days after you last said it"
      top={<Notice />}
      bottom={<Show when={picked()}>{(m) => <Fate id={m().key} next={() => setKey(after(all(), m().key))} />}</Show>}
    >
      <Show when={ready()} fallback={<Waiting />}>
        <Show
          when={all().length}
          fallback={
            <EmptyState
              testTag="none"
              icon="hourglass"
              title="Nothing runs out"
              description="What names a ticket, a pull request or a commit, and what you tell it for a week, ends 7 days after you last said it."
            />
          }
        >
          <Scroll weight={1}>
            <Column padding={[16, 16, 12, 16]}>
              <Text testTag="head" role="display">
                {head()}
              </Text>
            </Column>
            <Column padding={[0, 12, 16, 12]}>
              <Timeline
                testTag="lanes"
                now={onTime()}
                nowLabel="Today"
                zone={clock().timezone}
                from={start()}
                to={end()}
                tracks={all().map((m, i) => lane(m, now(), i === 0 && (m.until ?? 0) - now() < SOON))}
                selected={picked()?.key}
                onSelect={setKey}
              />
            </Column>
          </Scroll>
        </Show>
      </Show>
    </Page>
  )
}

const after = (all: readonly Memory[], key: string): string => {
  const i = all.findIndex((m) => m.key === key)
  return (all[i + 1] ?? all[i - 1])?.key ?? ''
}

/** The one picked: until when it is told, and the ways out of it. */
export function Fate(props: { id: string; next: () => void }) {
  const kept = useKept(() => props.id)
  return (
    <Show when={kept()}>
      {(m) => {
        const now = () => moment().now
        const over = () => (m().until ?? 0) <= now()
        const names = () => namesWork(m().text)
        /** Said again, its ticket would still be closed. */
        const closed = () => m().until === 0
        const fate = () => {
          const until = m().until ?? 0
          if (closed()) return 'Its ticket was closed, so no chat is told it any more.'
          const p = parts(clock(), until)
          const on = `${WEEKDAY_NAMES[p.weekday]} ${p.day}`
          if (over()) return `No chat is told it since ${on}.`
          return `${m().note ? 'An agent’s note' : times(m().said)}, ${dayTime(moment(), m().last)}. Told until ${on}, then no more.`
        }
        return (
          <Column gap={10} padding={[14, 16]} testTag="fate">
            <Text role="heading" onPress={() => openPage(m())}>
              {m().text}
            </Text>
            <Text tone="secondary">{fate()}</Text>
            <Row gap={8} wrap>
              <Button
                testTag="without-number"
                kind="primary"
                small
                visible={closed()}
                onPress={() => openPage(m(), { edit: true })}
              >
                Say it without the ticket
              </Button>
              <Busy
                testTag="still"
                kind="primary"
                visible={!closed()}
                act={() => right(m(), { said: 'Told for 7 more days.' })}
              >
                {over() ? 'Tell it again' : 'Still true'}
              </Busy>
              <Busy
                testTag="stay"
                kind="outline"
                visible={!names() && m().tags.includes(WEEK_TAG)}
                act={() => forAWeek(m(), false, { said: 'It stays until you say otherwise.' })}
              >
                Keep for good
              </Busy>
              <Busy
                testTag="drop"
                kind="outline"
                act={async () => {
                  const next = props.next
                  if (await forget(m(), { said: 'Gone. No chat is told it.' })) next()
                }}
              >
                Let it go
              </Busy>
            </Row>
            <Text role="small" tone="muted" visible={names() && !closed()}>
              To keep it for good, say it without the number.
            </Text>
          </Column>
        )
      }}
    </Show>
  )
}
