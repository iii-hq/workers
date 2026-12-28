/**
 * What runs out (M16): each memory that ends as a lane of the days it is
 * told, and what to do with the one picked.
 */

import {
  Button,
  Column,
  createEffect,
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
  untrack,
} from '@iii-dev/native-ui'
import { forAWeek, forget, right } from '../actions'
import { useKept, useShown } from '../hand'
import { keyOf, type Memory, WEEK_TAG } from '../model/api'
import { descending } from '../model/order'
import { DAY, HOUR, MINUTE, midnight, parts, WEEKDAY_NAMES } from '../model/time'
import { dayTime, left, namesWork, times, WEEK } from '../model/words'
import { clock, keyFrom, mark, memories, memory, moment, onTime, place, ready } from '../store'
import { Answers, Busy, Notice, openPage, Waiting } from '../ui'
import { type Who, whatIs, whoAt, whoOf } from '../who'
import { unsaved } from '../writing'
import { More } from './week'

/** One that ended longer ago than this is only in Find. */
const PAST = 7 * DAY
const SOON = 3.5 * DAY
/** Drawn at first, and with each More. */
const LANES = 40

/** The end of its days: a ticket that is closed (0) ends it before, and nobody says when. */
const last = (m: Memory): number => m.until || m.last + WEEK

/** What ends, the soonest first, and at the end what ended already. */
export function ending(all: readonly Memory[], now: number): Memory[] {
  const [soon, over]: [Memory[], Memory[]] = [[], []]
  for (const m of all) {
    if (m.until === null || last(m) <= now - PAST) continue
    if (m.until > now) soon.push(m)
    else over.push(m)
  }
  // Of what ended, the closed tickets first.
  const soonest = (some: readonly Memory[]) => descending(some, (m) => -(m.until || now - PAST))
  return [...soonest(soon), ...soonest(over)]
}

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
          { at: from, for: Math.max(MINUTE, now - from) },
          // Drawn hollow for as long as it is to come: it begins a little after now.
          { at: now + HOUR, for: Math.max(HOUR, until - now - HOUR) },
        ],
  }
}

export function EndingPage(props: { params: JsonObject }) {
  const all = createMemo(() => ending(memories(), moment().now))
  const first = typeof props.params.id === 'string' ? keyFrom(props.params) : ''
  const [who, setWho] = createSignal<Who>('')
  const go = (m: Memory | null | undefined) => void setWho(m ? whoOf(m) : '')
  // The soonest is the first to look at. From there on it is the person who goes to another one.
  createEffect(() => {
    if (!ready() || who()) return
    const m = all()[0]
    setWho(untrack(() => (first ? whoAt(first) : '')) || (m ? whoOf(m) : ''))
  })
  const [most, setMost] = createSignal(LANES)
  const lanes = createMemo(() => all().slice(0, most()))
  const at = createMemo(() => {
    const now = whatIs(who())
    return all().findIndex((m) => m.key === now?.key)
  })
  /** The one to look at after this one; of one that is not there any more nobody knows the place: the soonest. */
  const next = () => all()[at() + 1] ?? all()[at() - 1]
  const now = () => moment().now
  const head = () => {
    const soon = all().filter((m) => (m.until ?? 0) > now() && (m.until ?? 0) - now() < SOON)
    if (!soon.length) return 'Nothing goes in the next days'
    const last = parts(clock(), soon[soon.length - 1].until ?? 0)
    return `${soon.length} ${soon.length === 1 ? 'goes' : 'go'} by ${WEEKDAY_NAMES[last.weekday]}`
  }
  const start = () => {
    const first = Math.min(now(), ...lanes().map((m) => (m.until ? m.until - WEEK : now())))
    return midnight(clock(), Math.max(first, now() - 2 * WEEK))
  }
  const end = () => midnight(clock(), Math.max(now(), ...lanes().map((m) => m.until ?? 0)), 1)
  return (
    <Page
      testTag="ending-page"
      title="What runs out"
      subtitle="7 days after you last said it"
      top={<Notice />}
      bottom={
        <Show when={ready() && who()}>
          <Fate id={who()} next={next()} go={go} />
        </Show>
      }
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
                labelWidth={300}
                now={onTime()}
                nowLabel="Today"
                zone={clock().timezone}
                from={start()}
                to={end()}
                tracks={lanes().map((m, i) => lane(m, now(), i === 0 && (m.until ?? 0) - now() < SOON))}
                selected={lanes()[at()]?.key}
                onSelect={(key: string) => go(memory(key))}
              />
            </Column>
            <More left={all().length - lanes().length} more={() => setMost((n) => n + LANES)} />
          </Scroll>
        </Show>
      </Show>
    </Page>
  )
}

/** The one picked: until when it is told, and the ways out of it. */
export function Fate(props: { id: Who; next: Memory | undefined; go: (m: Memory | undefined) => void }) {
  const kept = useKept(() => props.id)
  const shown = useShown(() => (kept() ? [kept() as Memory] : []))
  return (
    <Show when={kept()}>
      {(m) => {
        const now = () => moment().now
        const over = () => (m().until ?? 0) <= now()
        const names = () => namesWork(m().text)
        /** Said again, its ticket would still be closed. */
        const closed = () => m().until === 0
        /** Somebody made it stay, or a chat did: no day ends it. */
        const stays = () => m().gone === null && m().until === null
        const news = () => shown.news() ?? (stays() ? 'It stays now' : null)
        const got = () => {
          if (m().gone === null && !stays()) return shown.got()
          // Its new words run out too, or the next one does.
          const into = m().into && memory(keyOf(m().bank, m().into ?? ''))
          props.go(into && into.until !== null ? into : props.next)
        }
        const fate = () => {
          if (m().gone !== null || stays()) return ''
          const until = m().until ?? 0
          if (closed()) return 'Its ticket was closed, so no chat is told it any more.'
          const p = parts(clock(), until)
          const on = `${WEEKDAY_NAMES[p.weekday]} ${p.day}`
          if (over()) return `No chat is told it since ${on}.`
          return `${m().note ? 'An agent’s note' : times(m().said)}, ${dayTime(moment(), m().last)}. Told until ${on}, then no more.`
        }
        /** Does it, and goes on to the next: this one is of no day any more. */
        const leave = async (act: Promise<unknown>) => {
          const { next, go } = props
          if (await act) go(next)
        }
        return (
          <Column gap={10} padding={[14, 16]} testTag="fate">
            <Text role="heading" tone={m().gone === null ? 'default' : 'muted'} onPress={() => openPage(m())}>
              {m().text}
            </Text>
            <Text tone="secondary" visible={fate() !== ''}>
              {fate()}
            </Text>
            <Text testTag="unsaved" role="small" tone="muted" visible={unsaved().has(m().key)}>
              You began other words for it, and they are not saved.
            </Text>
            <Answers news={news()} about={mark(m())} got={got}>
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
                  about={mark(m())}
                  act={() => right(m(), { said: 'Told for 7 more days.' })}
                >
                  {over() ? 'Tell it again' : 'Still true'}
                </Busy>
                <Busy
                  testTag="stay"
                  kind="outline"
                  visible={!names() && m().tags.includes(WEEK_TAG)}
                  about={mark(m())}
                  act={() => leave(forAWeek(m(), false, { said: 'It stays until you say otherwise.' }))}
                >
                  Keep for good
                </Busy>
                <Busy
                  testTag="drop"
                  kind="outline"
                  about={mark(m())}
                  act={() => leave(forget(m(), { said: 'Gone. No chat is told it.' }))}
                >
                  Let it go
                </Busy>
              </Row>
            </Answers>
            <Text role="small" tone="muted" visible={names() && !closed() && !news()}>
              To keep it for good, say it without the number.
            </Text>
          </Column>
        )
      }}
    </Show>
  )
}
