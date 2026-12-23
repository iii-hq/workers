/** The first page on a phone: what needs me, what is on its way, then every project. */

import { Column, createMemo, type Hue, ListRow, Row, Scroll, Show, StatusDot, Text } from '@iii-dev/native-ui'
import type { Commit, Env, Project } from '../model/api'
import { isCounted, lastHours, type State, sum, WORD } from '../model/day'
import { goingOf, headline, needsOfAll, troubleOf } from '../model/needs'
import { inOrder } from '../model/versions'
import { many, needsOf } from '../model/words'
import type { World } from '../store'
import { DayBars } from '../ui/clock'
import { GoingCard, NeedCard, openEnv } from '../ui/need'
import { Each, Heading, isLong, StateMark, toneOf } from '../ui/parts'

/** An environment in few words, for a line under its name. */
export function briefly(env: Env, state: State, world: World): string {
  const latest = env.latest
  switch (state) {
    case 'failing':
      return troubleOf(env, world.known(env.id))
    case 'waits':
      return latest ? `#${latest.number} ${needsOf(latest)}` : WORD.waits
    case 'going':
      return latest ? `#${latest.number} is going live` : WORD.going
    case 'stopped':
      return env.status === 'deleting'
        ? 'Being deleted'
        : env.ownerOnly
          ? 'Stopped. Ask an owner of the team'
          : 'Stopped'
    case 'part':
      return 'Not every worker is ready'
    default:
      return WORD[state]
  }
}

export function Home(props: {
  world: World
  hue: (projectId: string) => Hue
  waiting: (projectId: string) => readonly Commit[] | null
}) {
  const w = () => props.world
  const needs = createMemo(() => needsOfAll(w().projects(), w().agents(), w().known))
  const going = createMemo(() => goingOf(w().projects()))
  const head = createMemo(() => headline(needs(), w().projects(), w().state))
  return (
    <Scroll weight={1} testTag="home">
      <Column gap={20} padding={[20, 16, 32, 16]}>
        <Column gap={4} testTag="headline">
          <Text role="display" maxLines={2}>
            {head().title}
          </Text>
          <Text role="large" tone="secondary">
            {head().detail}
          </Text>
        </Column>
        <Column gap={12} visible={needs().length + going().length > 0}>
          <Each of={needs()} id={(n) => n.key}>
            {(n) => (
              <NeedCard
                need={n()}
                world={w()}
                hue={props.hue(n().env.projectId)}
                commits={n().ready ? props.waiting(n().env.projectId) : null}
              />
            )}
          </Each>
          <Each of={going()} id={(g) => g.deployment.id}>
            {(g) => <GoingCard env={g().env} deployment={g().deployment} hue={props.hue(g().env.projectId)} />}
          </Each>
        </Column>
        <Heading title="PROJECTS" aside="the last 24 hours" />
        <Each of={w().projects()} id={(p) => p.id} first={4} step={2}>
          {(p) => <ProjectBlock project={p()} world={w()} hue={props.hue(p().id)} />}
        </Each>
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
        <Text role="small" tone="muted" maxLines={1}>
          {counted() ? many(sum(bars()?.requests ?? []), 'request') : 'No requests counted'}
        </Text>
      </Row>
      <Show when={counted() && bars()}>
        {(b) => <DayBars bars={b()} hue={props.hue} height={36} at={null} label={`${props.project.name}, 24 hours`} />}
      </Show>
      <Column>
        <Show when={envs().length === 0}>
          <Text role="small" tone="muted" padding={[8, 0]}>
            It has no environment yet
          </Text>
        </Show>
        <Each of={envs()} id={(e) => e.id}>
          {(e) => <EnvRow env={e()} world={props.world} />}
        </Each>
      </Column>
    </Column>
  )
}

export function EnvRow(props: {
  env: Env
  world: World
  selected?: boolean
  /** With its project's name: a list of everybody. */
  named?: boolean
  onPress?: () => void
}) {
  const state = () => props.world.state(props.env)
  const cut = () => !!props.named && isLong(props.env)
  return (
    <ListRow
      testTag={`env:${props.env.id}`}
      title={!props.named ? props.env.name : cut() ? props.env.project : `${props.env.project} ${props.env.name}`}
      subtitle={`${cut() ? `${props.env.name} · ` : ''}${briefly(props.env, state(), props.world)}`}
      subtitleTone={toneOf(state())}
      selected={props.selected}
      leading={<StateMark state={state()} />}
      trailing={
        <Text role="codeSmall" tone="muted" maxLines={1}>
          {props.env.current ? `#${props.env.current.number}` : ''}
        </Text>
      }
      onPress={props.onPress ?? (() => openEnv(props.env))}
    />
  )
}
