/**
 * A version on its way: built in blocks from the check at the ground up to
 * the address, beside the one that serves until it is ready. Each block is a
 * stage: solid when it is done, filling while it runs, an edge to come.
 */

import {
  Box,
  Column,
  createMemo,
  Divider,
  For,
  type JSX,
  Meter,
  Row,
  Show,
  Spacer,
  Text,
  Timestamp,
  type Tone,
} from '@iii-dev/native-ui'
import { cancel, cancelKey, isBusy } from '../actions'
import type { Deployment, Env, Group } from '../model/api'
import { canCancel, clock, doneOf, laidOut, type Step, stepsOf, usualOf } from '../model/deploys'
import { and, doing, titleOf } from '../model/words'
import { groupsAsk, now, useCanWrite, useRead } from '../store'
import { along } from './along'
import { Boxes } from './ink'
import { Deed, HoldButton, room, Small, share } from './parts'
import type { History } from './version'

const BLOCK = { w: 36, h: 40 }
/** Solid: two letters of the code face, for only letters have the ink with square corners. They leave a line between one and the next. */
const Solid = (props: { tone: Tone }) => (
  <Text role="codeSmall" size={30} tone={props.tone} maxLines={1} overflow="clip">
    ██
  </Text>
)
const Part = (props: { step: Step }) => (
  <Show
    when={props.step.status === 'passed' || props.step.status === 'failed'}
    fallback={
      <Boxes
        color="grey"
        width={BLOCK.w}
        height={BLOCK.h}
        of={partOf(doneOf(props.step, now()))}
        label={props.step.status === 'running' ? 'being made' : 'to come'}
      />
    }
  >
    <Solid tone={props.step.status === 'failed' ? 'danger' : 'default'} />
  </Show>
)
const partOf = (done: number) => {
  const full = Math.round(done * (BLOCK.h - 6))
  return [
    { x: 0, y: 0, w: BLOCK.w, h: BLOCK.h, edge: 1 },
    ...(full ? [{ x: 3, y: BLOCK.h - 3 - full, w: BLOCK.w - 6, h: full }] : []),
  ]
}

/** What a stage is doing, or comes to. */
function saysStep(s: Step, workers: readonly string[]): string | null {
  if (s.name === 'workers' && s.status !== 'passed')
    return [s.detail, and(workers, 3)].filter((x) => x).join(', ') || null
  if (s.name === 'routes_tls' && s.status === 'pending') return 'visitors move over'
  return s.detail
}

/** Its time: what it took, what it is taking, or what it usually takes. */
const StepTime = (props: { step: Step }) => (
  <Show
    when={props.step.status === 'running' && props.step.startedAt}
    fallback={
      <Text role="codeSmall" tone={props.step.took === null ? 'faint' : 'muted'} maxLines={1}>
        {props.step.took !== null ? clock(props.step.took) : props.step.usual ? `~${clock(props.step.usual)}` : ''}
      </Text>
    }
  >
    {(at) => <Timestamp at={at()} style="elapsed" role="codeSmall" />}
  </Show>
)

const StepName = (props: { step: Step; workers: readonly string[] }) => (
  <Column weight={1} gap={0}>
    <Text role="smallStrong" tone={props.step.status === 'pending' ? 'muted' : 'default'} maxLines={1}>
      {props.step.title}
    </Text>
    <Show when={saysStep(props.step, props.workers)}>{(text) => <Small maxLines={1}>{text()}</Small>}</Show>
  </Column>
)

/** The stages, the address on top: what was there before, what serves, and the new one beside their names and times. */
export function Tower(props: { history: History; d: Deployment }) {
  const h = () => props.history
  const steps = createMemo(() => stepsOf(props.d, h().all()))
  const down = createMemo(() => [...steps()].filter((s) => s.status !== 'skipped').reverse())
  const serving = () => h().env().current
  /** The one before what serves: on a phone and a desk there is room for its shadow. */
  const older = createMemo(() => {
    const s = serving()
    return s && room() !== 'fold'
      ? (h()
          .all()
          .find((x) => x.status === 'ready' && x.number < s.number) ?? null)
      : null
  })
  const groups = useRead<readonly Group[]>(() => groupsAsk(h().env()))
  const workers = () => (groups().value ?? []).flatMap((g) => g.workers)
  const mine = createMemo(() => {
    const s = serving()
    return new Map((s ? stepsOf(s, h().all()) : []).map((x) => [x.name, x]))
  })
  const laid = createMemo(() => {
    const all = steps().filter((s) => s.status !== 'skipped')
    const at = laidOut(all, now())
    return new Map(all.map((s, i) => [s.name, at[i]]))
  })
  const end = () => Math.max(1, ...[...laid().values()].map((x) => Math.max(x.to, x.usualTo ?? 0))) * 1.04
  // Three figures of a number whole in the largest text there is.
  const cell = (children: JSX.Element) => (
    <Column width={BLOCK.w + 6} align="center">
      {children}
    </Column>
  )
  return (
    <Column testTag="tower">
      <For each={down()}>
        {(s, i) => (
          <>
            <Row gap={room() === 'phone' ? 5 : 12} align="center" testTag={`step:${s.name}`}>
              <Show when={room() === 'fold'}>
                <Column weight={1} align="end">
                  <Small maxLines={1}>
                    {s.name === 'routes_tls'
                      ? serving()
                        ? 'Every visitor comes here'
                        : 'Nothing serves yet'
                      : s.name === 'build'
                        ? [serving()?.sha?.slice(0, 7), serving() && titleOf(serving() as Deployment, h().all())]
                            .filter((x) => x)
                            .join(', ')
                        : mine().get(s.name)?.took
                          ? `took ${clock(mine().get(s.name)?.took ?? 0)}`
                          : ''}
                  </Small>
                </Column>
              </Show>
              <Show when={older()}>{cell(<Solid tone="dim" />)}</Show>
              <Show when={serving()}>{cell(<Solid tone="default" />)}</Show>
              <Show when={room() === 'fold'}>
                <Spacer size={16} />
              </Show>
              {cell(<Part step={s} />)}
              <Show
                when={room() === 'desk'}
                fallback={
                  <Row weight={1} gap={8} align="center">
                    <StepName step={s} workers={workers()} />
                    <StepTime step={s} />
                  </Row>
                }
              >
                <Row width={196} gap={8} align="center">
                  <StepName step={s} workers={workers()} />
                  <StepTime step={s} />
                </Row>
                <Column weight={1}>
                  <Lane at={laid().get(s.name)} end={end()} status={s.status} />
                </Column>
              </Show>
            </Row>
            {/* The address is not built like the others: it moves, and only when all of them are done. */}
            <Show when={i() === 0 && s.name === 'routes_tls'}>
              <Spacer size={14} />
            </Show>
          </>
        )}
      </For>
      <Row gap={room() === 'phone' ? 6 : 12} align="center">
        <Show when={room() === 'fold'}>
          <Spacer weight={1} />
        </Show>
        <Show when={older()}>{(o) => cell(<Mark n={o().number} tone="faint" />)}</Show>
        <Show when={serving()}>{(o) => cell(<Mark n={o().number} tone="default" />)}</Show>
        <Show when={room() === 'fold'}>
          <Spacer size={16} />
        </Show>
        {cell(<Mark n={props.d.number} tone="default" />)}
        <Small weight={1} maxLines={1}>
          {room() === 'desk' ? '' : 'from the ground up'}
        </Small>
        <Show when={room() === 'desk'}>
          <Small maxLines={1}>Thick, this time. Thin, what it usually takes.</Small>
        </Show>
      </Row>
    </Column>
  )
}
/** Without its `#` on a phone, where larger text leaves no room for it: cut, a number is another one. */
const Mark = (props: { n: number; tone: Tone }) => (
  <Text role="codeSmall" tone={props.tone} maxLines={1}>
    {room() === 'phone' ? String(props.n) : `#${props.n}`}
  </Text>
)

/** On a desk, when each stage was: this time, and under it what it usually takes. */
function Lane(props: {
  at: { from: number; to: number; usualTo: number | null } | undefined
  end: number
  status: Step['status']
}) {
  const bar = (to: number, thickness: number, tone: Tone) => {
    const from = props.at?.from ?? 0
    return (
      <Row width={-1}>
        {along([
          <Spacer weight={Math.max(0.001, from / props.end)} />,
          <Meter
            weight={Math.max(0.004, (to - from) / props.end)}
            thickness={thickness}
            max={1}
            values={[1]}
            tones={[tone]}
          />,
          <Spacer weight={Math.max(0.001, 1 - to / props.end)} />,
        ])}
      </Row>
    )
  }
  return (
    <Box width={-1} height={BLOCK.h}>
      <Column width={-1} height={BLOCK.h} gap={4} justify="center">
        <Show when={(props.at?.to ?? 0) > (props.at?.from ?? 0)}>
          {bar(
            props.at?.to ?? 0,
            10,
            props.status === 'failed' ? 'danger' : props.status === 'running' ? 'muted' : 'secondary',
          )}
        </Show>
        <Show when={props.at?.usualTo}>{(to) => bar(to(), 3, 'faint')}</Show>
      </Column>
      <Column width={-1} height={BLOCK.h} justify="end">
        <Divider />
      </Column>
    </Box>
  )
}

/** Its name and how long it has been on its way. */
export function GoingTitle(props: { history: History; d: Deployment }) {
  const usual = () => usualOf(props.history.all(), props.d)
  const queued = () => props.d.status === 'queued'
  return (
    <Column gap={4} testTag="going">
      <Row gap={12} align="start">
        <Text role="title" size={room() === 'phone' ? 28 : 26} maxLines={3} weight={1}>
          {queued() ? `#${props.d.number} waits its turn` : `#${props.d.number} is going live`}
        </Text>
        <Column align="end" gap={4}>
          <Timestamp at={props.d.startedAt ?? props.d.createdAt} style="elapsed" role="code" size={28} />
          <Show when={usual()}>{(ms) => <Small testTag="usual">{`usually ${clock(ms())}`}</Small>}</Show>
        </Column>
      </Row>
      <Small maxLines={2}>{titleOf(props.d, props.history.all())}</Small>
      <Small maxLines={3} testTag="until">
        {[
          props.d.detail && queued() ? `It is ${props.d.detail}.` : queued() ? null : `It is ${doing(props.d)}.`,
          props.history.env().current
            ? `#${props.history.env().current?.number} serves until it is ready.`
            : 'Nothing serves until it is ready.',
        ]
          .filter((x) => x)
          .join(' ')}
      </Small>
    </Column>
  )
}

/** Stops it: held, and only while iii cloud still can. */
export function CancelButton(props: { env: Env; d: Deployment; small?: boolean }) {
  const can = useCanWrite()
  return (
    <Show when={can()}>
      <Deed>
        <Show
          when={canCancel(props.d)}
          fallback={
            <Small align="center" weight={share()} maxLines={2} testTag="too-late">
              Its address is moving over: it can’t be stopped any more
            </Small>
          }
        >
          <HoldButton
            testTag={`cancel:${props.d.id}`}
            production={props.env.production}
            kind="outline"
            weight={share()}
            small={props.small}
            loading={isBusy(cancelKey(props.d))}
            onHeld={() => void cancel(props.env, props.d)}
          >
            Hold to cancel
          </HoldButton>
        </Show>
      </Deed>
    </Show>
  )
}
