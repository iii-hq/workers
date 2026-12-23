/**
 * The versions of an environment as a row of the brand's "i"s: the taller,
 * the longer it took to go live; a red one never did, and an edge is on its
 * way. Under each, how long it served.
 *
 * The bodies are the bars of a chart, for only a chart fills any height with
 * the ink of the theme; the dots and the edges lie under it, so that it
 * takes the taps.
 */

import {
  Box,
  Chart,
  Column,
  createMemo,
  For,
  type Hue,
  iii,
  type JSX,
  Row,
  Show,
  Spacer,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import type { Bars } from '../model/api'
import { clock, doneOf, numberAt, servedFor, slotsOf, stepsOf, type Turn, type Went } from '../model/deploys'
import { requestsHeard, servedHeard, tookHeard } from '../model/heard'
import type { Rect } from '../model/png'
import { edgeOf } from '../model/release'
import { sameList } from '../model/same'
import { DAY, HOUR, lasting, MINUTE, many } from '../model/words'
import { along, left, right } from './along'
import { Axis } from './clock'
import { Boxes, Ink } from './ink'
import { Small } from './parts'

/** In a chart and a meter `default` is a color of their own; the ink of the theme is `secondary`. */
const TONE: Record<Went, Tone> = { live: 'secondary', past: 'secondary', failed: 'danger', never: 'dim', coming: 'dim' }
const GAP = 2
/** The line around the one that is chosen: its dot stands over it. */
const RING = 4
/** A dot is one letter of the code face: as wide as the bars are, near enough. */
const DOT = 16
const minutes = (ms: number) => Math.round((ms / MINUTE) * 10) / 10

/** What a bar says of its version. */
const saysOf = (t: Turn): string => {
  const n = `#${t.d.number}`
  if (t.went === 'coming') return `${n}, on its way`
  if (t.went === 'failed') return `${n}, didn’t go live`
  if (t.next?.same) return `${n}, went up as #${t.next.d.number}`
  if (t.went === 'never') return `${n}, never went live`
  return `${n}${t.took === null ? '' : `, ${clock(t.took)} to go live`}`
}
/** How tall a version stands, in minutes: one on its way as tall as it usually gets. */
const heightOf = (t: Turn, usual: number | null): number => minutes(t.went === 'coming' ? (usual ?? 0) : (t.took ?? 0))

/** A bar of the chart has a word of its own for its color: one drawn here says only what `saysOf` does. */
const drawn = (t: Turn): boolean => t.went === 'coming' || t.went === 'failed'
const BAR = 7

/** What stands over a bar, or in its place: the dot, the body of one that failed, or the whole edge of one on its way. */
function Over(props: { turn: Turn; px: number; chosen: boolean }) {
  const t = () => props.turn
  const px = () => props.px + (props.chosen ? RING : 0)
  const done = () => {
    const steps = stepsOf(t().d, [])
    return steps.length ? steps.reduce((a, s) => a + doneOf(s, 0), 0) / steps.length : 0
  }
  return (
    <Show
      when={t().went === 'coming'}
      fallback={
        <>
          <Show when={t().went === 'live' || t().went === 'past'}>
            <Ink of="d" tone={TONE[t().went]} label={null} />
          </Show>
          <Show when={t().went === 'failed'} fallback={<Spacer size={px() + (t().went === 'never' ? 0 : GAP)} />}>
            <Boxes
              color="red"
              width={BAR + (props.chosen ? 2 * RING : 0)}
              height={Math.max(2, Math.round(px()))}
              of={failedOf(Math.max(2, Math.round(px())), props.chosen)}
            />
          </Show>
        </>
      }
    >
      <Boxes
        color="grey"
        width={BAR}
        height={Math.max(24, Math.round(px()))}
        of={edgeOf({ w: BAR, h: Math.max(24, Math.round(px())), dot: 6, gap: 3 }, done())}
      />
    </Show>
  )
}
/** A body without its dot; chosen, with the line around it that the chart gives the others. */
const failedOf = (h: number, chosen: boolean): Rect[] =>
  chosen
    ? [
        { x: RING, y: RING, w: BAR, h: Math.max(1, h - RING) },
        { x: 0, y: 0, w: BAR + 2 * RING, h, edge: 1.5 },
      ]
    : [{ x: 0, y: 0, w: BAR, h }]

/** The newest versions side by side, oldest first. */
export function Turns(props: {
  turns: readonly Turn[]
  usual: number | null
  now: number
  hue: Hue
  selected: string | null
  onSelect: (id: string) => void
  height: number
  /** At the ends of the line under it, so that they take no band of their own. */
  older?: JSX.Element
  newer?: JSX.Element
}) {
  const at = () => props.turns.findIndex((t) => t.d.id === props.selected)
  const top = createMemo(() => Math.max(1, ...props.turns.map((t) => heightOf(t, props.usual))))
  /** The bars leave room for the dots. */
  const room = () => props.height - DOT
  const px = (t: Turn) => (heightOf(t, props.usual) / top()) * room()
  const pick = (i: number) => {
    const t = props.turns[Math.floor(i / slots())]
    if (t) props.onSelect(t.d.id)
  }
  /** How many slots a version has, the middle one its own: a bar as narrow as an "i" however few there are. */
  const slots = createMemo(() => 2 * Math.max(0, Math.round(iii.env.width / props.turns.length / 20 - 0.5)) + 1)
  const wide = <T,>(of: (t: Turn) => T, empty: T): T[] =>
    props.turns.flatMap((t) => Array.from({ length: slots() }, (_, i) => (i === (slots() - 1) / 2 ? of(t) : empty)))
  const unit = () => (props.turns.some((t) => (servedFor(t, props.now) ?? 0) > 2 * DAY) ? DAY : HOUR)
  return (
    <Column gap={4} testTag="turns">
      <Box width={-1} height={props.height}>
        {/* What each of them is, its number under it says. */}
        <Row
          width={-1}
          height={props.height}
          a11yLabel={`${props.turns.filter((t) => t.went === 'live' || t.went === 'past').length} of ${props.turns.length} went live`}
        >
          <For each={along(props.turns)}>
            {(t) => (
              <Column weight={1} height={props.height} justify="end" align="center">
                <Over turn={t} px={px(t)} chosen={t.d.id === props.selected} />
              </Column>
            )}
          </For>
        </Row>
        <Column width={-1} height={props.height} justify="end">
          <Chart
            testTag="took"
            a11yLabel={tookHeard(
              props.turns.map((t) => t.took),
              props.usual,
              props.turns.filter((t) => t.went === 'failed').length,
            )}
            kind="bar"
            width={-1}
            height={room()}
            series={wide<number | null>((t) => (drawn(t) ? null : heightOf(t, null) || null), null)}
            tones={wide<Tone>((t) => TONE[t.went], 'dim')}
            labels={wide<string>(saysOf, '')}
            unit="min"
            max={top()}
            thresholds={props.usual ? [{ value: minutes(props.usual), tone: 'muted' }] : null}
            selected={at() < 0 ? null : at() * slots() + (slots() - 1) / 2}
            onSelect={pick}
          />
        </Column>
      </Box>
      <Row width={-1}>
        <For each={along(props.turns)}>
          {(t) => (
            <Column weight={1} align="center">
              {/* In a large type a number that doesn't fit ends in dots: cut, it would be another number. */}
              <Text
                role="codeSmall"
                testTag={`turn:${t.d.number}`}
                a11yLabel={saysOf(t)}
                tone={t.d.id === props.selected ? 'default' : t.went === 'failed' ? 'danger' : 'faint'}
                maxLines={1}
                onPress={() => props.onSelect(t.d.id)}
              >
                {String(t.d.number)}
              </Text>
            </Column>
          )}
        </For>
      </Row>
      <Chart
        testTag="served"
        a11yLabel={servedHeard(props.turns.map((t) => ({ number: t.d.number, ms: servedFor(t, props.now) })))}
        kind="bar"
        stack="opposed"
        width={-1}
        height={Math.round(props.height * 0.5)}
        series={[
          wide<number | null>(() => null, null),
          wide<number | null>((t) => {
            const ms = servedFor(t, props.now)
            return ms === null ? null : Math.round((ms / unit()) * 10) / 10
          }, null),
        ]}
        labels={wide<string>((t) => `#${t.d.number} served ${lasting(servedFor(t, props.now) ?? 0)}`, '')}
        hues={[props.hue, props.hue]}
        unit={unit() === DAY ? 'days' : 'h'}
        onSelect={pick}
      />
      <Row width={-1} gap={4} align="center">
        {along([
          props.older,
          <Small weight={1} maxLines={2} align="center">
            {`Up, how long it took to go live${props.usual ? ', the line is the usual' : ''}. Down, how long it served.`}
          </Small>,
          props.newer,
        ])}
      </Row>
    </Column>
  )
}

/** Two hours each: as iii cloud counts a week of requests. */
const SLOTS = 84
const WEEK = 7 * DAY

/** Seven days on one line: each version where it went up, over the requests where they are still counted. */
export function Week(props: {
  from: number
  now: number
  turns: readonly Turn[]
  bars: Bars | null
  usual: number | null
  /** The longest of all the weeks, in minutes, so that they compare. */
  top: number
  hue: Hue
  selected: string | null
  onSelect: (id: string) => void
  height: number
  /** Those whose number and dot are drawn already: the bars of all of them come at once. */
  drawn: ReadonlySet<string>
}) {
  const slots = createMemo(() => slotsOf(props.turns, props.from, props.from + WEEK, SLOTS, props.now))
  const here = createMemo(() => slots().flatMap((t) => (t ? [t] : [])))
  const n = (went: Went) => here().filter((t) => t.went === went).length
  const live = () => n('live') + n('past')
  const at = () => slots().findIndex((t) => t?.d.id === props.selected)
  /** By their ids, which stay: with each minute that goes by none is drawn again. */
  const places = createMemo(() => new Map(slots().flatMap((t, i) => (t ? [[t.d.id, { t, i }] as const] : []))))
  const ids = createMemo<readonly string[]>(() => [...places().keys()].filter((id) => props.drawn.has(id)), [], {
    equals: sameList,
  })
  const LABEL = 16
  const room = () => props.height - DOT - LABEL
  const px = (t: Turn) => (heightOf(t, props.usual) / props.top) * room()
  const pick = (i: number) => {
    // A finger is wider than two hours: the nearest one.
    const near = slots()
      .map((t, k) => ({ t, far: Math.abs(k - i) }))
      .filter((x) => x.t && x.far <= 4)
      .sort((a, b) => a.far - b.far)[0]
    if (near?.t) props.onSelect(near.t.d.id)
  }
  /** How tall the requests stand, in points: a number goes over them. */
  const REQUESTS = () => Math.round(props.height * 0.45)
  const under = createMemo(() => {
    const all = props.bars?.requests ?? []
    const most = Math.max(1, ...all.map((x) => x ?? 0))
    return all.map((x) => ((x ?? 0) / most) * REQUESTS())
  })
  return (
    <Row gap={12} align="start" testTag="week">
      <Column width={84} gap={2}>
        <Timestamp at={props.from + DAY / 2} style="date" role="smallStrong" />
        <Small>{live() ? `${live()} live` : 'none live'}</Small>
        <Text role="small" tone="danger" visible={n('failed') > 0}>
          {`${n('failed')} failed`}
        </Text>
      </Column>
      <Column weight={1}>
        <Box width={-1} height={props.height}>
          <Show when={props.bars}>
            {(b) => (
              <Column width={-1} height={props.height} justify="end">
                <Chart
                  kind="bar"
                  width={-1}
                  height={REQUESTS()}
                  series={[...b().requests]}
                  hues={[props.hue]}
                  a11yLabel={requestsHeard('Its week, two hours a bar', b())}
                />
              </Column>
            )}
          </Show>
          <For each={ids()}>
            {(id) => {
              // One that is leaving keeps its place until it is gone.
              const one = createMemo<{ t: Turn; i: number }>(
                (had) => places().get(id) ?? had,
                places().get(id) as { t: Turn; i: number },
                { equals: (a, b) => a.t === b.t && a.i === b.i },
              )
              const [t, i] = [() => one().t, () => one().i]
              const chosen = () => id === props.selected
              const tall = () => px(t()) + (chosen() ? RING : 0)
              const place = createMemo(() => numberAt(slots(), i(), under()))
              const served = () => t().went !== 'failed' && t().went !== 'never'
              return (
                <Column width={-1} height={props.height} justify="end" a11yLabel={saysOf(t())}>
                  <Row width={-1} visible={place().free || chosen()}>
                    {along([
                      <Spacer weight={i() + 0.5} visible={!place().left} />,
                      <Column
                        weight={place().left ? i() + 0.5 : SLOTS - i() - 0.5}
                        align={place().left ? right() : left()}
                      >
                        <Text
                          role="codeSmall"
                          tone={chosen() ? 'default' : t().went === 'failed' ? 'danger' : 'muted'}
                          maxLines={1}
                        >
                          {String(t().d.number)}
                        </Text>
                      </Column>,
                      <Spacer weight={SLOTS - i() - 0.5} visible={place().left} />,
                    ])}
                  </Row>
                  <Spacer size={Math.max(0, place().over - tall() - (served() ? DOT : 0))} />
                  {/* As wide as its bar's slot, so that it stands right over it. */}
                  <Row width={-1}>
                    {along([
                      <Spacer weight={Math.max(0.001, i())} />,
                      <Column weight={1} align="center">
                        <Over turn={t()} px={px(t())} chosen={chosen()} />
                      </Column>,
                      <Spacer weight={Math.max(0.001, SLOTS - i() - 1)} />,
                    ])}
                  </Row>
                </Column>
              )
            }}
          </For>
          <Column width={-1} height={props.height} justify="end">
            <Chart
              testTag="week-took"
              a11yLabel={`${many(here().length, 'version')} in these seven days`}
              kind="bar"
              width={-1}
              height={room()}
              series={slots().map((t) => (t && !drawn(t) ? heightOf(t, null) || 0.1 : null))}
              tones={slots().map((t) => (t ? TONE[t.went] : 'dim'))}
              labels={slots().map((t) => (t ? saysOf(t) : ''))}
              unit="min"
              max={props.top}
              selected={at() < 0 ? null : at()}
              onSelect={pick}
            />
          </Column>
        </Box>
        <Axis span={{ from: props.from, to: props.from + WEEK }} at={null} every={DAY} />
      </Column>
    </Row>
  )
}
export const WEEKS = 4
/** The last weeks, the newest at the foot. The newest ends with the hours still being counted. */
export const weeksFrom = (bars: Bars | null, now: number): number[] => {
  const newest = bars ? bars.from : now - WEEK
  return Array.from({ length: WEEKS }, (_, i) => newest - (WEEKS - 1 - i) * WEEK)
}
export const topOf = (turns: readonly Turn[], usual: number | null): number =>
  Math.max(1, ...turns.map((t) => heightOf(t, usual)))
