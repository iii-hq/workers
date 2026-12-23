/** What was done to a project, one under the other on a thread, with the requests on both sides of each change. */

import {
  type Accessor,
  Box,
  Column,
  createMemo,
  Divider,
  type Hue,
  Icon,
  type IconName,
  iii,
  Row,
  Show,
  Spacer,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Bars, Env } from '../model/api'
import { startOf } from '../model/day'
import type { Rect } from '../model/png'
import { type Around, afterText, aroundOf, type Event, OUTCOME, settingsText, type What } from '../model/thread'
import { useRead } from '../store'
import { AtMoment, DayBars } from './clock'
import { changesAsk } from './config'
import { Boxes } from './ink'
import { openEnv } from './need'
import { EnvTag, room, Small } from './parts'
import { Release } from './release'
import { openDeploy } from './version'

const ICON: Partial<Record<What, IconName>> = {
  settings: 'sliders-horizontal',
  value: 'pencil',
  power: 'power',
  restart: 'rotate-cw',
  other: 'dot',
}
const [TIME, MARK, GAP] = [62, 20, 10]
/** Before the thread, on a desk; else over the words, where a time has the width its person's text needs. */
const before = () => (room() === 'desk' ? TIME + GAP : 0)
const BAR = 10
const LEAST = 44
/** Down to what was changed right before it. */
const DOTS: readonly Rect[] = [0, 6, 12, 18, 24].map((y) => ({ x: 0, y, w: 2, h: 2 }))
/** The time a worker went down again and again, as long as the thread has room: a line for each. */
function Broken(props: { e: Event; now: number }) {
  const tall = () => Math.min(120, Math.max(LEAST, props.e.times.length * 12))
  const lines = (): Rect[] => {
    const from = props.e.at ?? props.now
    const long = Math.max(1, (props.e.until ?? props.now) - from)
    return props.e.times.slice(0, 40).map((at) => ({
      x: 0,
      y: Math.round((1 - Math.min(1, Math.max(0, (at - from) / long))) * (tall() - 3)),
      w: BAR,
      h: 3,
    }))
  }
  return (
    <Boxes
      color="red"
      width={BAR}
      height={tall()}
      of={[{ x: 0, y: 0, w: BAR, h: tall(), edge: 1 }, ...lines()]}
      label={props.e.until === null ? 'it goes on' : 'it is over'}
    />
  )
}

/** Where it leads: the version, the page it was changed on, the environment as it was then. */
export function goOf(e: Event, env: Env | undefined): (() => void) | null {
  if (!env) return null
  if (e.deployment) return () => openDeploy(env, e.deployment as string)
  if (e.what === 'trouble') return () => openEnv(env, e.at)
  if (e.what === 'live' || e.what === 'failed') return () => void iii.nav.push('env', { id: env.id, tab: 'deploys' })
  const page = ({ settings: 'config', value: 'values', restart: 'machines', power: 'machines' } as const)[
    e.what as 'settings'
  ]
  return page ? () => void iii.nav.push(page, { id: env.id }) : null
}

const TALL = 40
const LINE: readonly Rect[] = [{ x: 0, y: 0, w: 2, h: TALL }]
/** The requests before and after it, with a line where it was. */
function Beside(props: { around: Around; at: number; hue: Hue; label: string }) {
  const b = () => props.around.bars
  const went = () => props.around.went
  return (
    <Column gap={4} align="end" testTag="around">
      <Box width={-1} height={TALL} contentAlign="bottomStart">
        <DayBars bars={b()} hue={props.hue} height={TALL - 6} at={null} label={`${props.label}, before and after`} />
        <AtMoment at={props.at} span={{ from: b().from, to: startOf(b(), b().requests.length) }}>
          <Boxes color="grey" width={2} height={TALL} of={LINE} label="" />
        </AtMoment>
      </Box>
      <Show when={went()}>
        {(o) => (
          <Small tone={o() === 'failed' || o() === 'still' ? 'danger' : 'muted'} maxLines={2} align="end">
            {OUTCOME[o()]}
          </Small>
        )}
      </Show>
    </Column>
  )
}

export function EventRow(props: {
  e: Event
  all: readonly Event[]
  env: Env | undefined
  hue: Hue
  now: number
  /** The requests of its environment: by the quarter of an hour, and seven days of them. */
  day: Bars | null
  week: Bars | null
  /** With its date: it is of another day. */
  dated: boolean
  /** The thread ends here. */
  last: boolean
  /** Many environments: each says which it is. */
  tagged: boolean
}) {
  const e = () => props.e
  const trouble = () => e().what === 'trouble'
  const changes = useRead(() => {
    const [n, env] = [e().version, props.env]
    return n && env ? changesAsk(env, n) : null
  })
  /** What it changed, once that is read: a version of the settings by itself is a number. */
  const said = createMemo(() => {
    const c = changes().value
    return (c && settingsText(c, e().version as number)) ?? { title: e().title, text: e().text }
  })
  const around = createMemo(() => {
    const { at, what } = e()
    return at !== null && (what === 'live' || what === 'settings' || what === 'restart')
      ? aroundOf(at, props.day, props.week)
      : null
  })
  const after = () => (trouble() ? afterText(e(), props.all) : null)
  const go = createMemo(() => goOf(e(), props.env))
  const mark = () => (
    <Show when={!trouble()} fallback={<Broken e={e()} now={props.now} />}>
      <Show
        when={ICON[e().what]}
        fallback={
          <Release
            state={
              e().what === 'failed'
                ? 'failed'
                : e().what === 'coming'
                  ? 'coming'
                  : e().deployment && props.env?.current?.id === e().deployment
                    ? 'live'
                    : 'past'
            }
          />
        }
      >
        {(icon) => <Icon name={icon()} size={16} tone="muted" />}
      </Show>
    </Show>
  )
  const Whose = () => (
    <Row gap={8} align="center" wrap visible={!!e().who || (props.tagged && !!props.env)}>
      <Text role="small" maxLines={1} visible={!!e().who}>
        {e().who?.name ?? ''}
      </Text>
      <Show when={props.tagged && props.env}>{(env: Accessor<Env>) => <EnvTag env={env()} />}</Show>
    </Row>
  )
  const When = () => (
    <>
      <Timestamp visible={props.dated} at={e().at} style="date" role="small" tone="secondary" />
      <Timestamp visible={e().at !== null} at={e().at} style="time" role="codeSmall" tone="muted" />
      <Small visible={e().at === null}>now</Small>
    </>
  )
  return (
    <Row gap={12} align="start" testTag={`event:${e().id}`}>
      <Column weight={1} gap={2}>
        <Row gap={GAP} align="start">
          <Show when={before()}>
            <Column width={TIME}>
              <When />
            </Column>
          </Show>
          <Column width={MARK} align="center">
            {mark()}
          </Column>
          <Column weight={1} gap={3}>
            <Show when={!before()}>
              <Row gap={6} align="center">
                <When />
              </Row>
            </Show>
            <Text
              role="strong"
              tone={trouble() || e().what === 'failed' ? 'danger' : 'default'}
              maxLines={3}
              testTag={`say:${e().id}`}
              onPress={go() ?? undefined}
            >
              {said().title}
            </Text>
            <Small visible={!!said().text} maxLines={3}>
              {said().text ?? ''}
            </Small>
            <Show when={trouble()}>
              <Whose />
            </Show>
          </Column>
        </Row>
        {/* The thread goes down beside the words to the next one: only a row gives a line its height. */}
        <Show
          when={!trouble()}
          fallback={
            <Show when={after()} fallback={<Spacer size={16} />}>
              {(text) => (
                <Row gap={GAP} align="center" padding={[2, 0, 6, before()]}>
                  <Column width={MARK} align="center">
                    <Boxes color="red" width={2} height={26} of={DOTS} label="" />
                  </Column>
                  <Text role="smallStrong" tone="danger" weight={1} testTag="after">
                    {text()}
                  </Text>
                </Row>
              )}
            </Show>
          }
        >
          <Row gap={GAP + MARK / 2} align="stretch" padding={[0, 0, 0, before() + MARK / 2 - 1]}>
            <Divider vertical visible={!props.last} />
            <Column weight={1} padding={[2, 0, 22, 0]}>
              <Whose />
            </Column>
          </Row>
        </Show>
      </Column>
      <Show when={around()}>
        {(a) => (
          <Column width={room() === 'phone' ? 84 : 168}>
            <Beside around={a()} at={e().at as number} hue={props.hue} label={said().title} />
          </Column>
        )}
      </Show>
    </Row>
  )
}
