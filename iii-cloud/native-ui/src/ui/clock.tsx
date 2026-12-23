/**
 * One clock across every chart of a page: a line where the moment is, the
 * axis under them, and the moment in words. The catalogue draws no such
 * clock yet (`clock` on `Chart` and `Timeline` comes with catalogue 8): this
 * file draws it from today's pieces, and is the only one to change when it
 * does. A tap on a bar chooses the moment.
 */

import {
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
import { fraction } from '../model/versions'
import { grouped, many } from '../model/words'
import { along } from './along'
import { Ink } from './ink'
import { Small } from './parts'
import { DRAWN, Release, type ReleaseState, WORD } from './release'

/** The stretch of time a page's charts share. */
export interface Span {
  from: number
  to: number
}

/** Something at its place along the span, as tall as it is: stretched, it would take all the height a page has left on Android. */
export function AtMoment(props: { at: number | null; span: Span; children: JSX.Element }) {
  const f = () => (props.at === null ? null : fraction(props.at, props.span.from, props.span.to))
  return (
    <Show when={f() !== null}>
      <Row width={-1} align="start">
        {along([
          <Spacer weight={Math.max(0.0001, f() ?? 0)} />,
          props.children,
          <Spacer weight={Math.max(0.0001, 1 - (f() ?? 0))} />,
        ])}
      </Row>
    </Show>
  )
}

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
  /** Side by side with its number, where a row has no room over it. */
  small?: boolean
}) {
  return (
    // As tall as what is in it: the number and the "i" are text, and grow with their person's.
    <Box width={-1} testTag="marks">
      <For each={props.versions}>
        {(d) => (
          <AtMoment at={d.finishedAt ?? props.span.to} span={props.span}>
            <Mark
              d={d}
              small={props.small}
              state={
                d.status === 'failed'
                  ? 'failed'
                  : d.id === props.serving
                    ? 'live'
                    : d.status === 'ready'
                      ? 'past'
                      : 'coming'
              }
              onPress={props.onMoment && (() => props.onMoment?.(d.finishedAt ?? props.span.to - 1))}
            />
          </AtMoment>
        )}
      </For>
    </Box>
  )
}

/** The number over its "i": one thing to press and to hear, but for one on its way, whose edge is a picture. */
function Mark(props: { d: Deployment; state: ReleaseState; small?: boolean; onPress?: () => void }) {
  const own = () => ({
    testTag: `mark:${props.d.number}`,
    tone:
      ({ live: 'default', failed: 'danger' } as Partial<Record<ReleaseState, Tone>>)[props.state] ?? ('muted' as Tone),
    onPress: props.onPress,
  })
  const label = () => `#${props.d.number} ${WORD[props.state]}`
  const Both = () => (
    <>
      <Text role="codeSmall" maxLines={1} a11yLabel={label()} {...own()}>
        {`#${props.d.number}`}
      </Text>
      <Release state={props.state} label={null} />
    </>
  )
  return (
    <Show
      when={props.small || props.state === 'coming'}
      fallback={<Ink of={`#${props.d.number}/${DRAWN[props.state as 'live']}`} label={label()} {...own()} />}
    >
      <Show when={props.small} fallback={<Column align="center">{Both()}</Column>}>
        <Row gap={2} align="center">
          {Both()}
        </Row>
      </Show>
    </Show>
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
