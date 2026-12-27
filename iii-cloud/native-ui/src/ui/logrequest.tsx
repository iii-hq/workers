/** One request through every worker: a rail for each, what each wrote, and the silence between. */

import {
  type Accessor,
  type Bound,
  Column,
  createEffect,
  createList,
  createMemo,
  Divider,
  For,
  type Hue,
  List,
  ListRow,
  Row,
  Show,
  StatusDot,
  Text,
  type Tone,
} from '@iii-dev/native-ui'
import { type Env, iso } from '../model/api'
import { took, wrong } from '../model/logs'
import { newest } from '../model/logs-feed'
import type { LogLine } from '../model/logs-lines'
import { drawn, type Request, requestOf, type Span, since, spansOf } from '../model/logs-request'
import { HOUR, many, SECOND, why } from '../model/words'
import { type Ask, useRead } from '../store'
import { Boxes, type InkColor } from './ink'
import { Each, Heading, room, TONE, theRest } from './parts'

export interface Traced {
  request: Request | null
  /** It wrote more than is read. */
  cut: boolean
}
/** Its lines in the hours around the one it was found by. */
export const requestAsk = (e: Pick<Env, 'teamId' | 'id'>, trace: string, at: number): Ask<Traced> => ({
  key: `request ${e.id} ${trace}`,
  every: HOUR,
  run: async () => {
    const got = await newest(e, { trace_id: trace, since: iso(at - HOUR), until: iso(at + HOUR) }, 400)
    return { request: requestOf(got.lines), cut: got.cursor !== null }
  },
})

/** More rails than so many are only lines on a phone. */
const RAILS = 6
const [LANE, BAR, MARK] = [16, 6, 10]
/** The room of the times. */
const TIMES = 58
/** A step's height, by the lines its words take: the rails are as tall, so that they never break. */
const [ONE, TWO] = [58, 72]

/**
 * A rail for each worker: thin from start to end, and in the worker's own
 * color, thick, from the first line it wrote to its last. What is between two
 * lines is as tall as it was long. Every piece has a height of its own: in a
 * page that scrolls only the desktop makes one as tall as its row.
 */
export function Rails(props: {
  request: Request
  hueOf: (who: string) => Hue
  /** How wide it stands, and how tall all of its time is. */
  width: number
  whole: number
  open?: string
  onLine: (line: LogLine) => void
}) {
  const r = () => props.request
  const spans = createMemo(() => (r().who.length <= RAILS ? spansOf(r()) : []))
  const ink = (who: string): InkColor => {
    const hue = props.hueOf(who)
    return hue === 'none' ? 'grey' : hue
  }
  const words = () => (props.width - TIMES - spans().length * LANE - 28) / 7.6
  const Piece = (at: { span: Span; tall: number; on: boolean }) => (
    <Row width={LANE} justify="center">
      <Show when={at.on} fallback={<Divider vertical height={at.tall} />}>
        <Boxes
          color={ink(at.span.who)}
          width={BAR}
          height={at.tall}
          of={[{ x: 0, y: 0, w: BAR, h: at.tall }]}
          testTag={`bar:${at.span.who}`}
        />
      </Show>
    </Row>
  )
  /** Between two lines, `n` the one that ends it. */
  const Between = (at: { n: number; tall: number }) => (
    <For each={spans()}>{(s) => <Piece span={s} tall={at.tall} on={s.first < at.n && s.last >= at.n} />}</For>
  )
  /** Beside a line: a square on the rail of who wrote it. */
  const Beside = (at: { n: number; who: string; tall: number }) => (
    <For each={spans()}>
      {(s) => (
        <Show when={s.who === at.who} fallback={<Piece span={s} tall={at.tall} on={s.first < at.n && s.last > at.n} />}>
          <Column width={LANE} align="center">
            <Piece span={s} tall={(at.tall - MARK) / 2} on={s.first < at.n} />
            <Boxes color={ink(s.who)} width={MARK} height={MARK} />
            <Piece span={s} tall={(at.tall - MARK) / 2} on={s.last > at.n} />
          </Column>
        </Show>
      )}
    </For>
  )
  return (
    <Column testTag="rails">
      {/* Hundreds of them in one go would hold the screen. */}
      <Each of={r().steps} id={(s) => s.line.key} first={30} step={30}>
        {(s) => {
          const gap = () => drawn(s().gap, r().total, props.whole)
          const tall = () => (s().line.text.length > words() ? TWO : ONE)
          return (
            <>
              <Row align="center" visible={gap() > 0}>
                <Column width={TIMES} />
                <Between n={s().n} tall={gap()} />
                <Show when={s().n === r().longest}>
                  <Column weight={1} padding={[0, 0, 0, 14]} testTag="silence">
                    <Text role="title" size={room() === 'phone' ? 28 : 26}>
                      {took(s().gap)}
                    </Text>
                    <Text role="small" tone="muted" maxLines={2}>
                      {`nothing was written until ${s().line.who} did`}
                    </Text>
                  </Column>
                </Show>
              </Row>
              <Row align="center">
                <Text role="codeSmall" tone="muted" maxLines={1} width={TIMES}>
                  {since(s().after)}
                </Text>
                <Beside n={s().n} who={s().line.who} tall={tall()} />
                <Column weight={1}>
                  <ListRow
                    testTag="step"
                    title={s().line.text}
                    titleLines={2}
                    subtitle={
                      r().answered?.step === s().n ? `${s().line.who} · answered ${r().answered?.status}` : s().line.who
                    }
                    subtitleTone={
                      s().line.level === 'warn' || s().line.level === 'error' ? TONE[s().line.level] : undefined
                    }
                    hue={spans().length ? undefined : props.hueOf(s().line.who)}
                    selected={props.open === s().line.key}
                    onPress={() => props.onLine(s().line)}
                  />
                </Column>
              </Row>
            </>
          )
        }}
      </Each>
    </Column>
  )
}

interface NearRow {
  key: string
  sec: string
  who: string
  hue: Hue
  text: string
  tone: Tone
  role: 'body' | 'strong'
}
/** Everybody else while it lasted, and a little before and after. */
const [EARLY, LATE] = [2 * SECOND, 2 * SECOND]
const nearAsk = (
  e: Pick<Env, 'teamId' | 'id'>,
  trace: string,
  r: Request,
): Ask<{ lines: readonly LogLine[]; cut: boolean }> => ({
  key: `near ${e.id} ${trace}`,
  every: HOUR,
  run: async () => {
    const from = r.steps[0].line.at
    const got = await newest(e, { since: iso(from - EARLY), until: iso(from + r.total + LATE) }, 400)
    return { lines: got.lines, cut: got.cursor !== null }
  },
})
/** The log around it, with its own lines in the ink: whether another one held it. */
export function Near(props: {
  env: Pick<Env, 'teamId' | 'id'>
  trace: string
  request: Request
  hueOf: (who: string) => Hue
}) {
  const got = useRead<{ lines: readonly LogLine[]; cut: boolean }>(() => nearAsk(props.env, props.trace, props.request))
  const others = createMemo(() => (got().value?.lines ?? []).filter((l) => l.trace !== props.trace).length)
  const rows = createList<NearRow>({ key: 'key' })
  createEffect(() => {
    const from = props.request.steps[0].line.at
    // Alone, it stands beside this already.
    rows.set(
      (others() ? (got().value?.lines ?? []) : []).map((l) => {
        const mine = l.trace === props.trace
        return {
          key: l.key,
          sec: since(l.at - from),
          who: l.who,
          hue: props.hueOf(l.who),
          text: l.text,
          tone: wrong(l.level) ? TONE[l.level] : mine ? 'default' : 'muted',
          role: mine ? 'strong' : 'body',
        }
      }),
    )
  })
  return (
    <Column weight={theRest(0.5)} testTag="near">
      <Column padding={[20, 20, 8, 20]} gap={4}>
        <Heading title="WRITTEN AROUND IT" />
        <Text role="small" tone="muted" testTag="near-state">
          {got().error && !got().value
            ? `Couldn’t read it: ${why(got().error)}`
            : !got().value
              ? 'Reading…'
              : others()
                ? `${got().value?.cut ? 'At least ' : ''}${many(others(), 'line')} of others, from 2 seconds before to 2 seconds after`
                : got().value?.cut
                  ? 'It is only its own lines that could be read: there are too many.'
                  : 'Nobody else wrote a line while it lasted.'}
        </Text>
      </Column>
      <List
        testTag="near-lines"
        weight={1}
        source={rows}
        templates={[
          (row: Bound<NearRow>) => (
            <Row gap={10} align="start" padding={[5, 20]}>
              <Text role="codeSmall" tone="muted" text={row.sec} width={56} />
              <Row gap={8} width={92} align="center">
                <StatusDot hue={row.hue} />
                <Text role="small" maxLines={1} weight={1} text={row.who} />
              </Row>
              <Text weight={1} maxLines={3} role={row.role} tone={row.tone} text={row.text} />
            </Row>
          ),
        ]}
      />
    </Column>
  )
}

/** What stands where a request can't be shown. */
export const RequestState = (props: { traced: Accessor<{ value: Traced | null; error: unknown }>; why: string }) => (
  <Text role="small" tone="muted" padding={[8, 0]} testTag="request-state" visible={!props.traced().value?.request}>
    {props.traced().error
      ? `Couldn’t read it: ${props.why}`
      : props.traced().value
        ? 'None of its lines are kept any more.'
        : 'Reading…'}
  </Text>
)
