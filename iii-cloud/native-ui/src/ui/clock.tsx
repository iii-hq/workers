/**
 * One clock across every chart of a page: a line where the moment is, the
 * axis under them, and the moment in words. The catalogue draws no such
 * clock yet (`clock` on `Chart` and `Timeline` comes with catalogue 8): this
 * file draws it from today's pieces, and is the only one to change when it
 * does. A tap on a bar chooses the moment.
 */

import {
  type Accessor,
  Box,
  Button,
  Chart,
  Column,
  createMemo,
  Divider,
  For,
  type Hue,
  iii,
  type JSX,
  Meter,
  type NodeRef,
  Row,
  Show,
  Spacer,
  Text,
  Timeline,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import type { Bars, Deployment } from '../model/api'
import { badStretches, indexAt, startOf } from '../model/day'
import { failedHeard, requestsHeard } from '../model/heard'
import { APART, type Label, numbersOver, numberText, rangeText, stretchAt } from '../model/over'
import { reuse, sameList } from '../model/same'
import { fraction } from '../model/versions'
import { grouped, many } from '../model/words'
import { along, left } from './along'
import { Ink } from './ink'
import { Small } from './parts'
import { DRAWN, Release, type ReleaseState, WORD } from './release'

/** The stretch of time a page's charts share. */
export interface Span {
  from: number
  to: number
}

/**
 * Something at its place along the span, its middle at that time (model/over.ts), and as tall as it is: stretched, it
 * would take all the height a page has left on Android. `wide`: how wide it is, in dp; missing, it is only a line.
 */
export function AtMoment(props: {
  at: number | null
  span: Span
  wide?: number
  chart?: number
  children: JSX.Element
}) {
  const f = () => (props.at === null ? null : fraction(props.at, props.span.from, props.span.to))
  const place = createMemo(() => stretchAt(f() ?? 0, props.wide ?? 0, props.chart))
  return (
    <Show when={f() !== null}>
      <Row width={-1} align="start">
        {along([
          <Spacer weight={Math.max(NONE, place().before)} />,
          <Show when={props.wide} fallback={props.children}>
            <Column weight={place().own ? undefined : place().wide} align="center">
              {props.children}
            </Column>
          </Show>,
          <Spacer weight={Math.max(NONE, place().after)} />,
        ])}
      </Row>
    </Show>
  )
}
/** A part of a row that is as good as nothing: 0 is no part. */
const NONE = 0.0001

/** A chart with the clock's line under it, so that the chart still takes the taps. */
export function Clocked(props: { at: number | null; span: Span; height: number; children: JSX.Element }) {
  return (
    <Box width={-1} height={props.height}>
      <AtMoment at={props.at} span={props.span}>
        <Divider vertical height={props.height} />
      </AtMoment>
      {props.children}
    </Box>
  )
}

/** A red line over each stretch that failed: a few errors among thousands of requests are too low to see as a bar. */
function BadLine(props: { bars: Bars }) {
  const parts = createMemo(() => {
    const end = props.bars.from + props.bars.requests.length * props.bars.every
    let at = props.bars.from
    const out: { bad: boolean; wide: number }[] = []
    const to = (t: number, bad: boolean) => {
      if (t > at) out.push({ bad, wide: (t - at) / props.bars.every })
      at = Math.max(at, t)
    }
    for (const b of badStretches(props.bars)) {
      to(b.from, false)
      to(b.to, true)
    }
    to(end, false)
    return along(out)
  })
  return (
    <Row width={-1} height={LINE} testTag="bad" a11yLabel="Red where requests failed">
      <For each={parts()}>
        {(p) =>
          p.bad ? (
            <Meter weight={p.wide} thickness={LINE} values={[1]} max={1} tones={['danger']} />
          ) : (
            <Spacer weight={p.wide} />
          )
        }
      </For>
    </Row>
  )
}
const LINE = 2

/** `67 of 667 failed`, `512 requests`: what a bar says when it is touched. */
const barText = (b: Bars, i: number): string =>
  b.errors[i] ? `${grouped(b.errors[i])} of ${grouped(b.requests[i])} failed` : many(b.requests[i], 'request')

/**
 * Requests as bars, with the ones that failed in red at their foot; a tap
 * chooses the moment. The catalogue stacks bars only away from a line in the
 * middle: here two charts of one scale lie on each other, the failures over
 * the requests, and the one on top takes the taps and says both numbers.
 */
export function DayBars(props: {
  bars: Bars
  hue: Hue
  height: number
  at: number | null
  onMoment?: (at: number) => void
  /** Whose they are and from when: how many is said with it (model/heard.ts). */
  label: string
  max?: number
  testTag?: string
}) {
  const selected = () => (props.at === null || !props.onMoment ? null : indexAt(props.bars, props.at))
  const failed = createMemo(() => props.bars.errors.some((n) => n > 0))
  const max = createMemo(() => props.max ?? Math.max(1, ...props.bars.requests))
  const pick = () =>
    props.onMoment
      ? (i: number) => {
          // A stretch the host counted on since: the newest one there is.
          const at = startOf(props.bars, Math.min(i, props.bars.requests.length - 1))
          props.onMoment?.(at + props.bars.every / 2)
        }
      : undefined
  const requests = (alone: boolean) => (
    <Chart
      testTag={props.testTag}
      a11yLabel={requestsHeard(props.label, props.bars)}
      kind="bar"
      width={-1}
      height={alone ? props.height : props.height - LINE - 2}
      series={[...props.bars.requests]}
      hues={[props.hue]}
      max={max()}
      zeros={props.bars.asOf !== null}
      selected={selected()}
      onSelect={alone ? pick() : undefined}
    />
  )
  return (
    <Show when={failed()} fallback={requests(true)}>
      <Column width={-1} gap={2}>
        <BadLine bars={props.bars} />
        <Box width={-1} height={props.height - LINE - 2}>
          {requests(false)}
          <Chart
            testTag={props.testTag && `${props.testTag}:failed`}
            a11yLabel={failedHeard(props.label, props.bars)}
            kind="bar"
            width={-1}
            height={props.height - LINE - 2}
            series={props.bars.errors.map((n) => n || null)}
            labels={props.bars.requests.map((_, i) => barText(props.bars, i))}
            tones={props.bars.errors.map(() => 'danger')}
            max={max()}
            onSelect={pick()}
          />
        </Box>
      </Column>
    </Show>
  )
}

/** The hours under the charts, with the moment chosen on them. */
export function Axis(props: { span: Span; at: number | null; every: number; testTag?: string }) {
  return (
    <Timeline
      testTag={props.testTag}
      width={-1}
      from={props.span.from}
      to={props.span.to}
      zone={iii.env.timeZone}
      labelWidth={0}
      tracks={[]}
      highlights={
        props.at === null
          ? null
          : [{ at: Math.floor(props.at / props.every) * props.every, for: props.every, label: 'the moment chosen' }]
      }
    />
  )
}

/** The versions that went live inside the span, each at its time: a tap goes to the moment it did. */
export function Marks(props: {
  versions: readonly Deployment[]
  span: Span
  serving: string | null
  onMoment?: (at: number) => void
  /** How wide the chart under them is, as far as the page knows: by it the numbers that would touch are said together. */
  width: number
}) {
  const marks = createMemo(() =>
    props.versions
      .map((d) => ({ d, at: d.finishedAt ?? props.span.to }))
      .sort((a, b) => a.at - b.at)
      .flatMap(({ d, at }): Mark[] => {
        const f = fraction(at, props.span.from, props.span.to)
        const state: ReleaseState =
          d.status === 'failed' ? 'failed' : d.id === props.serving ? 'live' : d.status === 'ready' ? 'past' : 'coming'
        // One on its way stands at the end, which is no moment of the span.
        return f === null ? [] : [{ id: d.id, number: d.number, at: f, state, time: Math.min(at, props.span.to - 1) }]
      }),
  )
  return (
    <Over marks={marks()} width={props.width} onPress={props.onMoment && ((m) => props.onMoment?.(m.time as number))} />
  )
}

export interface Mark {
  id: string
  number: number
  /** 0 to 1 along the chart. */
  at: number
  state: ReleaseState
  /** The moment of the span it leads to. */
  time?: number
  /** What a screen reader says of it; missing: its number and what it does. */
  heard?: string
}
const markTone = (state: ReleaseState): Tone => (state === 'live' ? 'default' : state === 'failed' ? 'danger' : 'muted')
/** The widest an "i" is, with room for larger text. */
const STEM = 10
const ALL: Span = { from: 0, to: 1 }

/**
 * Each "i" at its own time, right over the chart, and their numbers in a line
 * over them. What is pressed and heard is the number: it goes on down over its
 * "i", so that a finger has both.
 */
export function Over(props: { marks: readonly Mark[]; width: number; onPress?: (m: Mark) => void }) {
  // What says the same is the same, and stays by its id: with each minute that goes by nothing here is drawn again.
  const marks = createMemo<readonly Mark[]>((had) => reuse(had, props.marks), [])
  const byId = createMemo(() => new Map(marks().map((m) => [m.id, m])))
  // One that is leaving is as it was.
  const markOf = (id: string) => createMemo<Mark>((had) => byId().get(id) ?? had, byId().get(id) as Mark)
  const ids = createMemo<readonly string[]>(() => marks().map((m) => m.id), [], { equals: sameList })
  const line = createMemo<{ labels: (Label & { id: string })[]; after: number }>(
    (had) => {
      const { labels, after } = numbersOver(marks(), props.width, !!props.onPress)
      return reuse(had, { labels: labels.map((l) => ({ id: l.of.map((i) => marks()[i].id).join(' '), ...l })), after })
    },
    { labels: [], after: 0 },
  )
  const labelOf = (key: string) => line().labels.find((l) => l.id === key)
  const keys = createMemo<readonly string[]>(() => line().labels.map((l) => l.id), [], { equals: sameList })
  return (
    // As tall as what is in it: the number and the "i" are text, and grow with their person's.
    <Box width={-1} contentAlign="bottomStart" testTag="marks">
      <Box
        width={-1}
        contentAlign="bottomStart"
        a11yLabel={`${many(ids().length, 'version')} at ${ids().length === 1 ? 'its' : 'their'} time`}
      >
        <For each={ids()}>
          {(id) => {
            const m = markOf(id)
            return (
              <AtMoment at={m().at} span={ALL} wide={STEM} chart={props.width}>
                <Show when={m().state !== 'coming' && m().state} fallback={<Release state="coming" label={null} />}>
                  {(state) => <Ink of={DRAWN[state() as 'live']} tone={markTone(state())} label={null} />}
                </Show>
              </AtMoment>
            )
          }}
        </For>
      </Box>
      <Row width={-1} align="start">
        {along([
          <For each={along(keys())}>
            {(key) => {
              const at = createMemo<Label>((had) => labelOf(key) ?? had, labelOf(key) as Label)
              return (
                <>
                  {along([
                    <Spacer weight={Math.max(NONE, at().before)} />,
                    <Numbers of={key.split(' ').map(markOf)} at={at()} onPress={props.onPress} />,
                  ])}
                </>
              )
            }}
          </For>,
          <Spacer weight={Math.max(NONE, line().after)} />,
        ])}
      </Row>
    </Box>
  )
}

/** Over its "i" too: two lines with nothing in them, as tall as that in any size of text. */
const DOWN = '\n\u00a0\n\u00a0'
const heardAs = (m: Mark): string => m.heard ?? `#${m.number} ${WORD[m.state]}`

/** One number, or two side by side, each its own; of more the first and the last, and a press asks which. */
function Numbers(props: { of: readonly Accessor<Mark>[]; at: Label; onPress?: (m: Mark) => void }) {
  let more: NodeRef | null = null
  const all = () => props.of.map((m) => m())
  const pads = (before: number, after: number): [number, number, number, number] =>
    left() === 'start' ? [0, after, 0, before] : [0, before, 0, after]
  const ask = async () => {
    const newest = all().reverse()
    const i = await iii.ui.actionMenu(more, {
      title: rangeText(newest.map((m) => m.number)),
      actions: newest.map((m) => ({ label: heardAs(m) })),
    })
    if (newest[i]) props.onPress?.(newest[i])
  }
  if (props.of.length < 3)
    return (
      <>
        {along(
          props.of.map((m, i) => (
            <Text
              role="codeSmall"
              testTag={`mark:${m().number}`}
              a11yLabel={heardAs(m())}
              tone={markTone(m().state)}
              padding={pads(i ? APART : props.at.left, i === props.of.length - 1 ? props.at.right : 0)}
              onPress={props.onPress && (() => props.onPress?.(m()))}
            >
              {`${numberText(m().number)}${DOWN}`}
            </Text>
          )),
        )}
      </>
    )
  return (
    <Text
      ref={(n: NodeRef) => {
        more = n
      }}
      role="codeSmall"
      testTag="marks-more"
      a11yLabel={all().map(heardAs).join(', ')}
      tone={all().some((m) => m.state === 'live') ? 'default' : 'muted'}
      padding={pads(props.at.left, props.at.right)}
      onPress={props.onPress && (() => void ask())}
    >
      {`${rangeText(all().map((m) => m.number))}${DOWN}`}
    </Text>
  )
}

/** The moment, in words and hours: `14:00 to 14:15`, or now. */
export function MomentLine(props: { at: number | null; every: number; tone?: Tone; onNow?: () => void }) {
  const from = () => Math.floor((props.at ?? 0) / props.every) * props.every
  return (
    <Row gap={6} align="center" testTag="moment">
      <Show
        when={props.at !== null}
        fallback={
          <Text role="smallStrong" tone={props.tone ?? 'default'}>
            Now
          </Text>
        }
      >
        <Timestamp at={from()} style="time" role="code" />
        <Small>to</Small>
        <Timestamp at={from() + props.every} style="time" role="code" />
        <Show when={props.onNow}>
          <Button testTag="to-now" kind="ghost" small onPress={() => props.onNow?.()}>
            Now
          </Button>
        </Show>
      </Show>
    </Row>
  )
}
