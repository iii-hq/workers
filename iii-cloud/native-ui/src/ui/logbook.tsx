/**
 * Two versions, the same age: the one before on the left page and this one on
 * the right, both so many minutes after they went live. A tap on a line
 * answers on the other page.
 */

import {
  type Accessor,
  Button,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  IconButton,
  type JSX,
  List,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import { type Deployment, iso } from '../model/api'
import { isFar, whyUnknown } from '../model/logs'
import { newest, queryOf } from '../model/logs-feed'
import { type Hole, type Hour, type LogLine, readTally, tallies, troubles } from '../model/logs-lines'
import { versionBefore, wentLive } from '../model/versions'
import { HOUR, lasting, MINUTE, SECOND, why } from '../model/words'
import { cloud, envPath, now, useRead } from '../store'
import { badOf, rightBefore, type Stream, Trouble, useRows, Voices } from './loglines'
import type { LogPlace } from './logplace'
import { BackButton } from './need'
import { part, theRest } from './parts'
import { Release } from './release'

/** The hours told of each version, and the minutes of them on a page. */
const [TOLD, PAGE] = [3 * HOUR, 3 * MINUTE]
const EVERY = 7.5 * MINUTE

interface Side {
  of: Accessor<Deployment | undefined>
  /** What only this version says. */
  only: 'new' | 'gone'
}
/** How it went from the time it went live; `from`: where the first bar stands, as an age. */
interface Aged {
  hour: Hour
  every: number
  from: number
}
interface Leaf {
  lines: readonly LogLine[]
  cut: boolean
}

export function Book(props: { place: LogPlace; stream: Stream; line: JSX.Element }) {
  const p = () => props.place
  const all = () => p().deployments()
  const mine = createMemo(() => {
    const id = p().filter().version ?? p().said().value?.compared?.deployment
    const live = wentLive(all())
    return live.find((d) => d.id === id) ?? live.find((d) => d.current) ?? live[0]
  })
  const before = createMemo(() => versionBefore(all(), mine()?.id) ?? undefined)
  /** Minutes and seconds after each went live. */
  const [age, setAge] = createSignal(0)
  const [onlyMine, setOnlyMine] = createSignal(false)
  const told = () => {
    const log = p().said().value
    return !!log && !whyUnknown(log)
  }

  const useHour = (d: Accessor<Deployment | undefined>): Accessor<Aged | null> => {
    const kept = useRead<Aged>(() => {
      const [e, v] = [p().env(), d()]
      const live = v?.finishedAt
      if (!v || !live) return null
      const q = queryOf(p().filter())
      return {
        key: `aged ${e.id} ${v.id} ${JSON.stringify(q)}`,
        every: now() - live > TOLD ? HOUR : MINUTE,
        run: async () => {
          // iii cloud counts by whole stretches of the clock: from the one it went live in.
          const from = Math.floor(live / EVERY) * EVERY
          const query = { ...q, deployment_id: v.id, since: iso(from), until: iso(from + TOLD) }
          const tally = readTally(await cloud(`${envPath(e)}/logs/histogram`, query))
          const every = tally?.every ?? EVERY
          const first = tally?.from ?? from
          const hour = tallies([tally], first, every, Math.min(100, Math.ceil(TOLD / every)))
          return { hour, every, from: first - live }
        },
      }
    })
    return () => kept().value
  }
  const [hours, hoursBefore] = [useHour(mine), useHour(before)]
  const max = () => Math.max(1, ...[hours(), hoursBefore()].flatMap((h) => (h ? badOf(h.hour) : [])).map((n) => n ?? 0))
  const barAt = (h: Aged | null) => (h ? Math.min(h.hour.rest.length - 1, Math.floor((age() - h.from) / h.every)) : 0)

  let going = 0
  /** To an age: where something went wrong in it, right before that. */
  const toBar = (i: number, side: Accessor<Deployment | undefined>, h: Aged) => {
    const live = side()?.finishedAt
    const start = h.from + i * h.every
    const turn = ++going
    setAge(Math.max(0, start))
    const level = h.hour.error[i] ? 'error' : h.hour.warn[i] ? 'warn' : null
    if (!live || !level) return
    const query = { ...queryOf(p().filter()), level, deployment_id: side()?.id as string }
    void rightBefore(p().env(), query, live + start, live + start + h.every).then((t) => {
      if (turn === going) setAge(Math.max(0, t - live))
    })
  }
  const step = (way: -1 | 1): number | undefined => {
    const h = hours()
    const at = barAt(h)
    const list = h ? troubles(h.hour) : []
    return way < 0 ? list.filter((i) => i < at).pop() : list.find((i) => i > at)
  }
  const go = (way: -1 | 1) => {
    const [i, h] = [step(way), hours()]
    if (i !== undefined && h) toBar(i, mine, h)
  }
  // It opens where this version first went wrong.
  let opened = false
  createEffect(() => {
    const h = hours()
    if (!h || opened) return
    opened = true
    const first = troubles(h.hour)[0]
    if (first !== undefined) toBar(first, mine, h)
  })

  const useLeaf = (d: Accessor<Deployment | undefined>, until: Accessor<number | null>) =>
    useRead<Leaf>(() => {
      const [e, v] = [p().env(), d()]
      const live = v?.finishedAt
      if (!v || !live) return null
      const q = queryOf(p().filter())
      const from = live + Math.floor(age() / SECOND) * SECOND
      const to = Math.min(from + PAGE, until() ?? Number.POSITIVE_INFINITY)
      return {
        key: `leaf ${e.id} ${v.id} ${from} ${JSON.stringify(q)}`,
        every: to > now() ? 15 * SECOND : HOUR,
        run: async () => {
          // It had another after it by then: at this age it no longer served.
          if (to <= from) return { lines: [], cut: false }
          const got = await newest(e, { ...q, deployment_id: v.id, since: iso(from), until: iso(to) }, 400)
          return { lines: got.lines.map((l) => ({ ...l, deployment: v.id })), cut: got.cursor !== null }
        },
      }
    })

  const Leaf = (side: Side & { hour: Accessor<Aged | null>; until: Accessor<number | null> }) => {
    const leaf = useLeaf(side.of, side.until)
    const lines = createMemo(() => {
      const had = leaf().value?.lines ?? []
      return onlyMine() && told() ? had.filter((l) => p().sentenceOf(l)?.state === side.only) : had
    })
    const holes = createMemo((): readonly Hole[] =>
      leaf().value?.cut ? [{ at: leaf().value?.lines[0]?.at ?? 0, text: 'There are more lines before these' }] : [],
    )
    const { rows, templates } = useRows(p(), lines, holes, onlyMine)
    const d = side.of
    return (
      <Show
        when={d()}
        fallback={
          <Text padding={16} tone="muted">
            There is no version before this one.
          </Text>
        }
      >
        <Column weight={1} testTag={`page-${side.only}`}>
          <Column gap={8} padding={[10, 16]}>
            <Row
              gap={10}
              align="center"
              a11yLabel={`#${d()?.number ?? ''}, ${d()?.message || 'Sent without a commit'}, live for ${lasting(now() - (d()?.finishedAt ?? now()))}`}
            >
              <Release state={side.only === 'new' ? 'live' : 'past'} label={null} />
              <Text role="title">{`#${d()?.number ?? ''}`}</Text>
              <Column weight={1}>
                <Text role="small" maxLines={1}>
                  {d()?.message || 'Sent without a commit'}
                </Text>
                <Row gap={4}>
                  <Text role="small" tone="muted">
                    live from
                  </Text>
                  <Timestamp
                    at={d()?.finishedAt ?? null}
                    style={isFar(d()?.finishedAt ?? now(), now()) ? 'dateTime' : 'time'}
                    role="small"
                    tone="muted"
                  />
                </Row>
              </Column>
            </Row>
            <Show when={side.hour()}>
              {(h: Accessor<Aged>) => (
                <Trouble
                  testTag={`aged-${side.only}`}
                  hour={h().hour}
                  at={barAt(h())}
                  max={max()}
                  onSelect={(i) => toBar(i, side.of, h())}
                />
              )}
            </Show>
          </Column>
          <Divider />
          <List
            testTag={`leaf-${side.only}`}
            weight={1}
            source={rows}
            templates={templates}
            empty={
              <Column padding={24} align="center">
                <Show when={leaf().value || leaf().error} fallback={<Spinner />}>
                  <Text role="small" tone="muted" align="center" testTag={`blank-${side.only}`}>
                    {leaf().error && !leaf().value
                      ? `Couldn’t read it: ${why(leaf().error)}`
                      : leaf().value?.lines.length
                        ? leaf().value?.cut
                          ? 'What was read of it here, the other says too. There are more lines.'
                          : 'Everything it says here, the other says too.'
                        : 'It said nothing at this age.'}
                  </Text>
                </Show>
              </Column>
            }
          />
        </Column>
      </Show>
    )
  }
  /** The answer, on the page the line isn't on: whether this version says it too. */
  const Answer = (side: { of: Accessor<Deployment | undefined> }) => (
    <Column weight={1} testTag="answer">
      <Row gap={8} align="center" padding={[8, 8, 0, 16]}>
        <Text role="strong" weight={1} testTag="says-it-too">
          {sayToo(side.of()?.number)}
        </Text>
        <IconButton testTag="close-answer" icon="x" label="Back to this page" onPress={() => p().setLine(null)} />
      </Row>
      {props.line}
    </Column>
  )
  const sayToo = (n: number | undefined): string => {
    const l = p().line()
    const s = l && told() ? p().sentenceOf(l) : undefined
    if (!s || s.state === 'unknown') return `Whether #${n ?? ''} says it too can’t be told`
    if (s.state === 'new' || s.state === 'gone') return `#${n ?? ''} never says this`
    return `#${n ?? ''} says this too`
  }
  /** The page a line isn't on answers for it. */
  const answers = (side: Side['only']) => {
    const of = p().line()?.deployment
    return !!of && of === (side === 'new' ? before() : mine())?.id
  }
  return (
    <Column weight={1} testTag="book">
      <Row gap={8} align="center" padding={[6, 16]}>
        <Text role="small" weight={1} testTag="age">
          {`Both pages ${age() < SECOND ? 'as they went live' : `${lasting(age())} after going live`}`}
        </Text>
        <IconButton
          testTag="age-before"
          icon="chevron-up"
          label="The trouble before"
          enabled={step(-1) !== undefined}
          onPress={() => go(-1)}
        />
        <IconButton
          testTag="age-after"
          icon="chevron-down"
          label="The trouble after"
          enabled={step(1) !== undefined}
          onPress={() => go(1)}
        />
        <BackButton env={p().env()} world={p().world} deployments={all()} small />
      </Row>
      <Divider />
      <Row weight={1} align="stretch">
        {/* As wide as each other, whatever is in them. */}
        <Column {...part(0.5)}>
          <Show when={!answers('gone')} fallback={<Answer of={before} />}>
            <Leaf of={before} only="gone" hour={hoursBefore} until={() => mine()?.finishedAt ?? null} />
          </Show>
        </Column>
        <Divider vertical />
        <Column weight={theRest(0.5)}>
          <Show when={!answers('new')} fallback={<Answer of={mine} />}>
            <Leaf of={mine} only="new" hour={hours} until={() => null} />
          </Show>
        </Column>
      </Row>
      <Divider />
      <Row align="center">
        <Column weight={1}>
          <Voices place={p()} stream={props.stream} />
        </Column>
        <Show when={told()}>
          <Row padding={[0, 16, 0, 0]}>
            <Button
              testTag="only-mine"
              kind={onlyMine() ? 'primary' : 'outline'}
              small
              onPress={() => setOnlyMine((on) => !on)}
            >
              Only what the other never says
            </Button>
          </Row>
        </Show>
      </Row>
    </Column>
  )
}
