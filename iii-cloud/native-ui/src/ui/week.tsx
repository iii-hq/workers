/** What every project sent up in seven days: on Home, and on a page of its own with each environment's part of it. */

import {
  type Accessor,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  Row,
  Spacer,
  Text,
  untrack,
} from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import { iOf } from '../model/release'
import { reuse, towards } from '../model/same'
import {
  joined,
  laid,
  newestOf,
  type Sent,
  sentOf,
  tallOf,
  WEEK,
  type WeekTold,
  type Went,
  weekOf,
} from '../model/week'
import { and, called, DAY, MINUTE } from '../model/words'
import { isLost, type Kept, now, unseenIn, useReads, type World } from '../store'
import { sentAsk } from '../week'
import { along } from './along'
import { Axis } from './clock'
import { Boxes, type InkColor } from './ink'
import { Each, huesOf } from './parts'

/** Less than this moves no bar: a week goes on by so much, and not at every answer. */
const BEAT = 5 * MINUTE
/** So many answers are counted at once: each by itself would count the week of all of them again. */
const AT_ONCE = 16
/** An environment's part of the week. */
interface Part {
  env: Env
  kept: Kept<readonly Sent[]> | undefined
  /** What was read of it, and why it wasn't; neither: nobody answered yet. */
  value: readonly Sent[] | null
  error: Error | null
  from: number
  sent: readonly Sent[]
}

export function useWeek(world: World) {
  const from = createMemo(() => Math.ceil(now() / BEAT) * BEAT - WEEK)
  /** Only where something went up in these days. */
  const moved = createMemo(() => world.envs().filter((e) => (newestOf(e)?.createdAt ?? 0) >= from()))
  const reads = useReads<readonly Sent[]>(() =>
    moved().map((e) => sentAsk(e, () => world.envs().find((x) => x.id === e.id) ?? e)),
  )
  /** How many didn't answer yet. */
  const waits = createMemo(
    () =>
      moved().filter((e) => {
        const kept = reads().get(`sent ${e.id}`)
        return !kept?.value && !kept?.error
      }).length,
  )
  const round = createMemo(() => Math.ceil(waits() / AT_ONCE))
  /** Each of them: what it sent up, as far as that was read. One that says the same stays the same. */
  const each = createMemo<readonly Part[]>((had) => {
    const before = new Map(had.map((x) => [x.env.id, x]))
    const [all, since] = [moved(), from()]
    const parts = () =>
      all.map((env): Part => {
        const kept = reads().get(`sent ${env.id}`)
        const [value, error, old] = [kept?.value ?? null, kept?.error ?? null, before.get(env.id)]
        if (old && old.env === env && old.value === value && old.error === error && old.from === since) return old
        const known = [env.current, env.latest].flatMap((d) => (d ? [sentOf(d)] : []))
        return { env, kept, value, error, from: since, sent: joined(value ?? [], known, since) }
      })
    return round() ? untrack(parts) : parts()
  }, [])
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
  /** What is known of it from the first moment on: the projects say the newest of each. */
  const told = createMemo(() => weekOf(each(), silent().length > 0 || round() > 0))
  /** The same once every one of them answered, or refused. */
  const all = createMemo((): Kept<WeekTold> => {
    const at = Math.min(...each().flatMap(({ kept }) => (kept?.at ? [kept.at] : [])))
    return {
      value: round() ? null : told(),
      at: Number.isFinite(at) ? at : null,
      error: each().find((x) => x.error)?.error ?? null,
    }
  })
  return { world, from, each, silent, waits, told, all }
}

/** A bar at its place. */
interface Drawn {
  id: string
  project: string
  went: Went
  x: number
  wide: number
  tall: number
}
/** A few at a time, each few in a step of their own: every bar that is new or moved is a picture to be made. */
function useFew(next: Accessor<readonly Drawn[]>): Accessor<readonly Drawn[]> {
  const [shown, setShown] = createSignal<readonly Drawn[]>([])
  createEffect(() => {
    if (shown() === next()) return
    const soon = setTimeout(() => setShown((had) => towards(had, next(), 8)), 0)
    onCleanup(() => clearTimeout(soon))
  })
  return shown
}
/** The week in words, and a bar for each that went up, at its time and in its project's color. */
export function Told(props: { of: ReturnType<typeof useWeek>; w: number; tall: number; big?: boolean }) {
  const { world, from, silent, waits, told, each } = props.of
  const hue = createMemo(() => huesOf(world.projects()))
  const span = createMemo(() => ({ from: from(), to: from() + WEEK }))
  const place = createMemo(() =>
    laid(
      told().bars.map((b) => b.sent.at),
      span(),
      props.w,
    ),
  )
  const bars = createMemo<{ w: number; all: readonly Drawn[] }>(
    (had) => {
      // The newest of each stand there while the rest is read: what comes would move them again and again.
      if (props.of.all().value === null && had.w === props.w) return had
      const [shares, { at, each: room }] = [tallOf(told().bars), place()]
      const next = at.map(({ i, x }): Drawn => {
        const { env, sent, went } = told().bars[i]
        // They are of a few heights: each height is another picture.
        const tall = Math.min(props.tall, 4 * Math.round((18 + shares[i] * (props.tall - 18)) / 4))
        return { id: `${env.id} ${sent.n}`, project: env.projectId, went, x, wide: room - (room > 6 ? 3 : 1), tall }
      })
      return { w: props.w, all: reuse(had.all, next) }
    },
    { w: 0, all: [] },
  )
  const few = useFew(() => bars().all)
  /** Each after the one before it, and then what is left of the week. */
  const row = createMemo<readonly { id: string; gap: number; bar: Drawn }[]>((had) => {
    let end = 0
    const next = few().map((bar) => {
      const gap = Math.max(0, bar.x - end)
      end = bar.x + bar.wide
      return { id: bar.id, gap, bar }
    })
    return reuse(had, next)
  }, [])
  const rest = () => {
    const last = few()[few().length - 1]
    return Math.max(0, props.w - (last ? last.x + last.wide : 0))
  }
  return (
    <>
      <Text role={props.big ? 'display' : 'strong'} maxLines={2} testTag="week-title">
        {told().title}
      </Text>
      <Text role="small" tone="muted" maxLines={props.big ? 6 : 2} testTag="week-text">
        {waits()
          ? `Still reading ${waits()} of ${each().length}.`
          : silent().length
            ? `Couldn’t read ${and(silent(), 3)}`
            : `${told().detail}${place().cut ? ` Of a day, the newest ${place().cut} are drawn.` : ''}`}
      </Text>
      <Spacer weight={1} />
      <Row width={-1} height={props.tall} align="end" a11yLabel={told().title}>
        {along([
          <Each of={along(row())} id={(b) => b.id} first={Number.POSITIVE_INFINITY}>
            {(b) =>
              along([
                <Spacer size={b().gap} />,
                <Boxes
                  color={b().bar.went === 'failed' ? 'red' : (hue()(b().bar.project) as InkColor)}
                  width={b().bar.wide}
                  height={b().bar.tall}
                  of={iOf(b().bar.went, b().bar.wide, b().bar.tall)}
                />,
              ])
            }
          </Each>,
          <Spacer size={rest()} />,
        ])}
      </Row>
      <Axis span={span()} at={null} every={DAY} />
    </>
  )
}
