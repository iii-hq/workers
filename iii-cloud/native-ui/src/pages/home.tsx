/** The first page on a phone: what needs me, what is on its way, then every project. */

import { Button, Column, createMemo, type Hue, iii, Row, Scroll, Show, StatusDot, Text } from '@iii-dev/native-ui'
import type { Project } from '../model/api'
import { isCounted, lastHours, sum } from '../model/day'
import { goingOf, type Need, needsOfAll } from '../model/needs'
import { reuse } from '../model/same'
import type { Crossing } from '../model/up'
import { inOrder } from '../model/versions'
import { many } from '../model/words'
import { headOf, useWaiting, useWorld, type World } from '../store'
import { LooseCards, WereLoose } from '../ui/agent'
import { mayBegin, openNew } from '../ui/begin'
import { DayBars } from '../ui/clock'
import { EnvRow } from '../ui/envrow'
import { AllPage } from '../ui/gate'
import { GoingCard, NeedCard } from '../ui/need'
import { Each, Heading, huesOf, Small } from '../ui/parts'
import { AgentsRow } from './agents'

interface Of {
  world: World
  hue: (projectId: string) => Hue
  waiting: (projectId: string) => Crossing | null
}
/** How it all is in words, then a card for each thing that waits for the person, and for each on its way. */
function Asks(props: Of) {
  const w = () => props.world
  const needs = createMemo<readonly Need[]>(
    (old) => reuse(old, needsOfAll(w().projects(), w().agents(), w().known, w().back)),
    [],
  )
  const going = createMemo(() => goingOf(w().projects()))
  const head = createMemo(() => headOf(w(), needs()))
  return (
    <>
      <Column gap={4} testTag="headline">
        <Text role="display" maxLines={2}>
          {head().title}
        </Text>
        <Text role="large" tone="secondary">
          {head().detail}
        </Text>
      </Column>
      <LooseCards world={w()} hue={props.hue} />
      <Column gap={12} visible={needs().length + going().length > 0}>
        <Each of={needs()} id={(n) => n.key}>
          {(n) => (
            <NeedCard
              need={n()}
              world={w()}
              hue={props.hue(n().env.projectId)}
              waiting={n().ready ? props.waiting(n().env.projectId) : null}
            />
          )}
        </Each>
        <Each of={going()} id={(g) => g.deployment.id}>
          {(g) => <GoingCard env={g().env} deployment={g().deployment} hue={props.hue(g().env.projectId)} />}
        </Each>
      </Column>
    </>
  )
}

/** The same, on a page of its own in a room of any size: a widget leads here. */
export function NeedsPage() {
  const world = useWorld()
  const hue = createMemo(() => huesOf(world.projects()))
  const waiting = useWaiting(world)
  return (
    <AllPage world={world} testTag="needs-you" title="Needs you">
      <Scroll weight={1}>
        <Column gap={20} width={Math.min(680, iii.env.width || 390)} padding={[20, 16, 32, 16]}>
          <Asks world={world} hue={hue()} waiting={waiting} />
        </Column>
      </Scroll>
    </AllPage>
  )
}

export function Home(props: Of) {
  const w = () => props.world
  return (
    <Scroll weight={1} testTag="home">
      <Column gap={20} padding={[20, 16, 32, 16]}>
        <Asks world={w()} hue={props.hue} waiting={props.waiting} />
        <AgentsRow world={w()} />
        <WereLoose world={w()} hue={props.hue} />
        <Heading title="PROJECTS" aside="the last 24 hours" />
        <Each of={w().projects()} id={(p) => p.id} first={0} step={1}>
          {(p) => <ProjectBlock project={p()} world={w()} hue={props.hue(p().id)} />}
        </Each>
        <Show when={mayBegin(w())}>
          <Row>
            <Button testTag="new-project" kind="ghost" icon="plus" onPress={openNew}>
              New project
            </Button>
          </Row>
        </Show>
      </Column>
    </Scroll>
  )
}

/** A project: its day as one strip, and a row for each of its environments. */
function ProjectBlock(props: { project: Project; world: World; hue: Hue }) {
  const envs = () => inOrder(props.project.envs)
  const main = () => envs()[0]
  const day = createMemo(() => (main() ? props.world.bars(main()) : null))
  const bars = createMemo(() => {
    const d = day()
    return d && lastHours(d, 24)
  })
  const counted = () => {
    const b = bars()
    return !!b && isCounted(b)
  }
  return (
    <Column gap={6} testTag={`project:${props.project.id}`}>
      <Row gap={8} align="center">
        <StatusDot hue={props.hue} />
        <Text role="strong" maxLines={1} weight={1}>
          {props.project.name}
        </Text>
        <Small maxLines={1}>{counted() ? many(sum(bars()?.requests ?? []), 'request') : 'No requests counted'}</Small>
      </Row>
      <Show when={counted() && bars()}>
        {(b) => <DayBars bars={b()} hue={props.hue} height={36} at={null} label={`${props.project.name}, 24 hours`} />}
      </Show>
      <Column>
        <Show when={envs().length === 0}>
          <Small padding={[8, 0]}>It has no environment yet</Small>
        </Show>
        <Each of={envs()} id={(e) => e.id}>
          {(e) => <EnvRow env={e()} world={props.world} />}
        </Each>
      </Column>
    </Column>
  )
}
