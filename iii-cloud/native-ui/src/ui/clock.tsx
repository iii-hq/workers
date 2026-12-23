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
  Divider,
  For,
  type Hue,
  iii,
  type JSX,
  Row,
  Show,
  Spacer,
  Text,
  Timeline,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import type { Bars, Deployment } from '../model/api'
import { indexAt, startOf } from '../model/day'
import { fraction } from '../model/versions'
import { Release } from './release'

/** The stretch of time a page's charts share. */
export interface Span {
  from: number
  to: number
}

/** Something at its place along the span. */
export function AtMoment(props: { at: number | null; span: Span; children: JSX.Element }) {
  const f = () => (props.at === null ? null : fraction(props.at, props.span.from, props.span.to))
  return (
    <Show when={f() !== null}>
      <Row width={-1} align="stretch">
        <Spacer weight={Math.max(0.0001, f() ?? 0)} />
        {props.children}
        <Spacer weight={Math.max(0.0001, 1 - (f() ?? 0))} />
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

/** Requests as bars, the ones that failed hanging under them in red; a tap chooses the moment. */
export function DayBars(props: {
  bars: Bars
  hue: Hue
  height: number
  at: number | null
  onMoment?: (at: number) => void
  label: string
  max?: number
  testTag?: string
}) {
  const selected = () => (props.at === null ? null : indexAt(props.bars, props.at))
  const failed = () => props.bars.errors.some((n) => n > 0)
  return (
    <Chart
      testTag={props.testTag}
      a11yLabel={props.label}
      kind="bar"
      width={-1}
      height={props.height}
      series={
        failed()
          ? [props.bars.requests.map((n, i) => Math.max(0, n - props.bars.errors[i])), [...props.bars.errors]]
          : [...props.bars.requests]
      }
      stack={failed() ? 'opposed' : 'beside'}
      hues={[props.hue]}
      tones={failed() ? [null, 'danger'] : null}
      max={props.max ?? null}
      zeros={props.bars.asOf !== null}
      selected={props.onMoment ? selected() : null}
      onSelect={
        props.onMoment
          ? (i: number) => {
              // A stretch the host counted on since: the newest one there is.
              const at = startOf(props.bars, Math.min(i, props.bars.requests.length - 1))
              props.onMoment?.(at + props.bars.every / 2)
            }
          : undefined
      }
    />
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
  hue: Hue
  serving: string | null
  onMoment?: (at: number) => void
  /** Side by side with its number, where a row has no room over it. */
  small?: boolean
}) {
  return (
    <Box width={-1} height={props.small ? 16 : 36} testTag="marks">
      <For each={props.versions}>
        {(d) => (
          <AtMoment at={d.finishedAt ?? props.span.to} span={props.span}>
            <Flow small={props.small}>
              <Text
                role="codeSmall"
                tone={d.status === 'failed' ? 'danger' : 'muted'}
                maxLines={1}
                testTag={`mark:${d.number}`}
                onPress={props.onMoment ? () => props.onMoment?.(d.finishedAt ?? props.span.to - 1) : undefined}
              >
                {`#${d.number}`}
              </Text>
              <Release
                size={props.small ? 14 : 16}
                hue={props.hue}
                state={
                  d.status === 'failed'
                    ? 'failed'
                    : d.id === props.serving
                      ? 'live'
                      : d.status === 'ready'
                        ? 'past'
                        : 'coming'
                }
                label={`#${d.number}`}
              />
            </Flow>
          </AtMoment>
        )}
      </For>
    </Box>
  )
}

const Flow = (props: { small?: boolean; children: JSX.Element }) => (
  <Show when={props.small} fallback={<Column align="center">{props.children}</Column>}>
    <Row gap={2} align="center">
      {props.children}
    </Row>
  </Show>
)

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
        <Text role="small" tone="muted">
          to
        </Text>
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
