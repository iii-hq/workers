/** What every project sent up in seven days: on Home, and on a page of its own with each environment's part of it. */

import { createMemo, Row, Spacer, Text } from '@iii-dev/native-ui'
import { iOf } from '../model/release'
import { joined, laid, newestOf, type Sent, sentOf, tallOf, WEEK, type WeekTold, weekOf } from '../model/week'
import { and, called, DAY } from '../model/words'
import { isLost, type Kept, now, unseenIn, useReads, type World } from '../store'
import { sentAsk } from '../week'
import { along } from './along'
import { Axis } from './clock'
import { Boxes, type InkColor } from './ink'
import { huesOf } from './parts'

export function useWeek(world: World) {
  const from = createMemo(() => now() - WEEK)
  /** Only where something went up in these days. */
  const moved = createMemo(() => world.envs().filter((e) => (newestOf(e)?.createdAt ?? 0) >= from()))
  const reads = useReads<readonly Sent[]>(() =>
    moved().map((e) => sentAsk(e, () => world.envs().find((x) => x.id === e.id) ?? e)),
  )
  /** Each of them: what it sent up, and whether that was read. */
  const each = createMemo(() =>
    moved().map((env) => {
      const kept = reads().get(`sent ${env.id}`)
      const known = [env.current, env.latest].flatMap((d) => (d ? [sentOf(d)] : []))
      return { env, kept, sent: joined(kept?.value ?? [], known, from()) }
    }),
  )
  /** Whose week can't be told: a team that wasn't read, and an environment that refuses. */
  const silent = createMemo(() => [
    ...unseenIn(world),
    // Where its team can't be read either, how old all of it is is said beside.
    ...each().flatMap(({ env, kept }) =>
      kept?.error && (!kept.value || (isLost(kept) && !world.silent().some((s) => s.team.id === env.teamId)))
        ? [called(env)]
        : [],
    ),
  ])
  /** Told once every one of them answered, or refused. */
  const all = createMemo((): Kept<WeekTold> => {
    const at = Math.min(...each().flatMap(({ kept }) => (kept?.at ? [kept.at] : [])))
    return {
      value: each().some(({ kept }) => !kept?.value && !kept?.error) ? null : weekOf(each(), silent().length > 0),
      at: Number.isFinite(at) ? at : null,
      error: each().find(({ kept }) => kept?.error)?.kept?.error ?? null,
    }
  })
  return { world, from, each, silent, all }
}

/** The week in words, and a bar for each that went up, at its time and in its project's color. */
export function Told(props: { of: ReturnType<typeof useWeek>; w: number; tall: number; big?: boolean }) {
  const { world, from, silent, all } = props.of
  const hue = createMemo(() => huesOf(world.projects()))
  const told = () => all().value?.bars ?? []
  const place = createMemo(() =>
    laid(
      told().map((b) => b.sent.at),
      { from: from(), to: now() },
      props.w,
    ),
  )
  const wide = () => place().each - (place().each > 6 ? 3 : 1)
  const bars = createMemo(() => {
    const shares = tallOf(told())
    return place().at.map(({ i, x }) => ({ ...told()[i], x, tall: Math.round(18 + shares[i] * (props.tall - 18)) }))
  })
  return (
    <>
      <Text role={props.big ? 'display' : 'strong'} maxLines={2} testTag="week-title">
        {all().value?.title}
      </Text>
      <Text role="small" tone="muted" maxLines={props.big ? 6 : 2} testTag="week-text">
        {silent().length
          ? `Couldn’t read ${and(silent(), 3)}`
          : `${all().value?.detail ?? ''}${place().cut ? ` Of a day, the newest ${place().cut} are drawn.` : ''}`}
      </Text>
      <Spacer weight={1} />
      <Row width={-1} height={props.tall} align="end" a11yLabel={all().value?.title}>
        {along(
          bars().flatMap((b, i) => [
            <Spacer size={b.x - (i ? bars()[i - 1].x + wide() : 0)} />,
            <Boxes
              color={b.went === 'failed' ? 'red' : (hue()(b.env.projectId) as InkColor)}
              width={wide()}
              height={b.tall}
              of={iOf(b.went, wide(), b.tall)}
            />,
          ]),
        )}
      </Row>
      <Axis span={{ from: from(), to: now() }} at={null} every={DAY} />
    </>
  )
}
