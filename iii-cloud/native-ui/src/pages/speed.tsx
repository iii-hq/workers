/** Of every hundred requests of an hour, how fast each came back: against the version before, or the day before. */

import {
  type Accessor,
  Button,
  Chart,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  iii,
  type JsonObject,
  Meter,
  Row,
  Scroll,
  Show,
  Spacer,
  Spinner,
  Text,
  Timestamp,
  untrack,
} from '@iii-dev/native-ui'
import type { Bars, Env } from '../model/api'
import { nth } from '../model/logs'
import { BANDS, bandAt, hourOf, lastHourBefore, quickOf, type Speed, speedOf } from '../model/speed'
import { servedAt } from '../model/versions'
import { DAY, many, why } from '../model/words'
import { trafficAsk, useRead, useWorld, type World, weekAsk } from '../store'
import { EnvFrame } from '../ui/envframe'
import { DayAxis, DayMarks, RequestsChart, usePlaceOf } from '../ui/moment'
import { Choice, Deed, Deeds, Footed, Heading, How, room, Small, share } from '../ui/parts'

export function SpeedPage(props: { params: JsonObject }) {
  const id = String(props.params.id ?? '')
  const world = useWorld(() => [id])
  return (
    <EnvFrame testTag="speed" world={world} id={id} tree={false} alone>
      {(e, hue) => <HowFast world={world} env={e} hue={hue} at={Number(props.params.at) || null} />}
    </EnvFrame>
  )
}

/** Each of the hundred, as high as it waited: what is slow has a tone of its own. */
/** As high as the slowest of them all, and a little over: a height nobody reached is only a gap. */
const topOf = (all: readonly (Speed | null)[]): number =>
  Math.max(...all.map((s) => (s ? bandAt(s, 100) + 1 : 1))) + 0.4
function Hundred(props: {
  of: Speed
  hue: Hue
  height: number
  top: number
  at?: number
  onPick?: (n: number) => void
  tag: string
  label: string
}) {
  const bands = createMemo(() => Array.from({ length: 100 }, (_, i) => bandAt(props.of, i + 1)))
  const edges = () => EDGES.slice(-Math.floor(props.top))
  const Bars100 = () => (
    <Chart
      testTag={props.tag}
      a11yLabel={`${props.label}: ${quickOf(props.of)} of 100 within 0.3 s`}
      kind="bar"
      width={-1}
      height={props.height}
      min={0}
      max={props.top}
      series={bands().map((b) => b + 1)}
      labels={bands().map((b, i) => `${nth(i + 1)}: ${BANDS[b]}`)}
      hues={[props.hue]}
      tones={bands().map((b) => (!props.onPick ? 'faint' : b > 2 ? 'warning' : b === 2 ? 'dim' : 'default'))}
      thresholds={props.onPick ? edges().map((_, i, all) => ({ value: all.length - i })) : null}
      selected={props.at === undefined ? null : props.at - 1}
      onSelect={props.onPick && ((i) => props.onPick?.(i + 1))}
    />
  )
  return (
    <Show when={props.onPick} fallback={<Bars100 />}>
      <Row gap={6}>
        {/* The chart writes over its bars: what each line is stands beside it, under the line. */}
        <Column width={room() === 'desk' ? 40 : 72} height={props.height}>
          <Spacer size={(props.height * (props.top - edges().length)) / props.top} />
          <For each={edges()}>
            {(edge) => (
              <Column height={props.height / props.top}>
                <Text role="codeSmall" tone="muted" maxLines={2}>
                  {edge}
                </Text>
              </Column>
            )}
          </For>
        </Column>
        <Column weight={1}>
          <Bars100 />
        </Column>
      </Row>
    </Show>
  )
}
const EDGES = ['5 s', '1.2 s', '0.3 s', '0.1 s']

function HowFast(props: { world: World; env: Accessor<Env>; hue: Accessor<Hue>; at: number | null }) {
  const place = usePlaceOf(props.world, props.env, props.hue, { hours: 24 }, () => false)
  untrack(() => place.setAt(props.at))
  const kept = useRead<Bars>(() => trafficAsk(props.env()))
  const day = () => kept().value
  const [than, setThan] = createSignal<'version' | 'day'>('version')
  const week = useRead<Bars>(() => (than() === 'day' ? weekAsk(props.env()) : null))
  const [n, setN] = createSignal(75)
  const hour = createMemo(() => (day() ? hourOf(day() as Bars, place.at()) : null))
  const speed = createMemo(() => {
    const h = hour()
    return h && day() ? speedOf(day() as Bars, h.from, h.to) : null
  })
  const all = () => place.deployments().value ?? []
  const serving = createMemo(() => (hour() ? servedAt(all(), (hour()?.to ?? 0) - 1) : null))
  const before = createMemo(() => (day() ? lastHourBefore(all(), day() as Bars, serving()) : null))
  /** What it is held against: null where nothing was read of it. */
  const other = createMemo((): { name: string; speed: Speed | null } | null => {
    const b = before()
    if (than() === 'version') return b && { name: `#${b.number}`, speed: speedOf(day() as Bars, b.from, b.to) }
    const h = hour()
    return h && week().value
      ? { name: 'the day before', speed: speedOf(week().value as Bars, h.from - DAY, h.to - DAY) }
      : null
  })
  const against = () => other()?.speed ?? null
  const top = () => topOf([speed(), against()])
  const wide = () => room() !== 'phone'
  const Reading = () => (
    <Column gap={14}>
      <Show when={speed()}>
        {(s) => (
          <>
            <Column gap={6} testTag="failures">
              <Meter
                values={[100 - s().failed, s().failed]}
                tones={['faint', 'danger']}
                labels={['answered', 'failed']}
                thickness={8}
                max={100}
              />
              <Small>
                {s().failed
                  ? `${s().failed} of the 100 failed. The counts don’t say which ones.`
                  : 'None of the 100 failed.'}
              </Small>
            </Column>
            <Row gap={16} align="center" testTag="waited">
              <Column weight={1} gap={2}>
                <Text role="strong">{`The ${nth(n())} waited ${BANDS[bandAt(s(), n())]}`}</Text>
                <Small visible={!!against()}>
                  {against() ? `With ${other()?.name} ${BANDS[bandAt(against() as Speed, n())]}` : ''}
                </Small>
              </Column>
            </Row>
          </>
        )}
      </Show>
      <Choice
        testTag="than"
        compact
        light
        options={[before() ? `Against #${before()?.number}` : 'The version before', 'Against the day before']}
        selected={than() === 'version' ? 0 : 1}
        onSelect={(i) => setThan(i ? 'day' : 'version')}
      />
      <Column gap={6}>
        <Heading title="PICK AN HOUR" />
        <DayMarks place={place} />
        <RequestsChart place={place} height={72} />
        <DayAxis place={place} />
      </Column>
    </Column>
  )
  const Hundreds = () => (
    <Column gap={12}>
      <How env={props.env()} hue={props.hue()} world={props.world} />
      <Column gap={2}>
        <Text role="title" size={wide() ? 26 : 28} testTag="speed-title" maxLines={2}>
          {speed() ? `${quickOf(speed() as Speed)} of 100 within 0.3 s` : 'Nothing was timed in this hour'}
        </Text>
        <Row gap={4} testTag="speed-when" wrap>
          <Show when={place.at() !== null}>
            <Timestamp at={hour()?.from} style="time" role="codeSmall" tone="muted" />
            <Small>to</Small>
            <Timestamp at={hour()?.to} style="time" role="codeSmall" tone="muted" />
          </Show>
          <Small>
            {[
              place.at() === null ? 'The last hour' : null,
              serving() ? `with #${serving()?.number}` : null,
              speed() ? many(speed()?.requests ?? 0, 'request') : null,
            ]
              .filter((x) => x)
              .join(', ')}
          </Small>
        </Row>
      </Column>
      <Show when={speed()}>
        {(s) => (
          <Hundred
            tag="hundred"
            top={top()}
            label="This hour"
            of={s()}
            hue={props.hue()}
            height={wide() ? 240 : 190}
            at={n()}
            onPick={setN}
          />
        )}
      </Show>
      <Show when={speed()}>
        <Column gap={4} testTag="against">
          <Small>
            {against()
              ? `${than() === 'version' ? `With ${other()?.name}, in its last hour,` : 'The day before'} it was ${quickOf(against() as Speed)} of 100`
              : than() === 'version'
                ? 'The version before isn’t in this day: nothing to hold it against'
                : week().value || week().error
                  ? 'Nothing was timed then'
                  : 'Reading the week…'}
          </Small>
          <Show when={against()}>
            {(s) => (
              <Hundred
                tag="hundred-then"
                label={other()?.name ?? ''}
                of={s()}
                hue={props.hue()}
                height={56}
                top={top()}
              />
            )}
          </Show>
        </Column>
      </Show>
    </Column>
  )
  const Foot = () => (
    <>
      <Divider />
      <Deeds padding={[10, 16]} testTag="foot">
        <Deed>
          <Button
            testTag="see-hour"
            kind="outline"
            weight={share()}
            onPress={() => void iii.nav.push('env', { id: props.env().id, at: (hour()?.to ?? 0) - 1 })}
          >
            See that hour
          </Button>
        </Deed>
        <Deed>
          <Button
            testTag="hour-log"
            kind="primary"
            weight={share()}
            onPress={() =>
              void iii.nav.push('logs', { id: props.env().id, from: hour()?.from ?? 0, to: hour()?.to ?? 0 })
            }
          >
            Its log
          </Button>
        </Deed>
      </Deeds>
    </>
  )
  return (
    <Show
      when={day()}
      fallback={
        <Show
          when={kept().error}
          fallback={
            <Column padding={32} align="center">
              <Spinner />
            </Column>
          }
        >
          {(e) => (
            <EmptyState
              testTag="speed-failed"
              icon="gauge"
              title="Couldn’t read how fast it is"
              description={`${why(e())}.`}
            />
          )}
        </Show>
      }
    >
      <Show
        when={day()?.asOf !== null}
        fallback={
          <EmptyState
            testTag="speed-uncounted"
            icon="gauge"
            title="Its requests aren’t counted"
            description="What only serves files has no counts."
          />
        }
      >
        <Column weight={1}>
          <Show
            when={wide()}
            fallback={
              <Footed gap={16} padding={[10, 16, 24, 16]} foot={<Foot />}>
                <Hundreds />
                <Reading />
              </Footed>
            }
          >
            <Row weight={1} align="stretch">
              <Scroll weight={1} padding={16}>
                <Hundreds />
              </Scroll>
              <Divider vertical />
              <Scroll weight={1} padding={16}>
                <Reading />
              </Scroll>
            </Row>
          </Show>
          <Show when={wide()}>
            <Foot />
          </Show>
        </Column>
      </Show>
    </Show>
  )
}
