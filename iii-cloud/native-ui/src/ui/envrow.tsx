/** Environments in a row each: alone, in a list of everybody, and down the side of a desk. */

import { Column, type Hue, ListRow, Row, Scroll, StatusDot, Text } from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import { isUp, type State, WORD } from '../model/day'
import { cameBack, partOf, troubleOf } from '../model/needs'
import { inOrder, isGoing } from '../model/versions'
import { needsOf } from '../model/words'
import type { World } from '../store'
import { openEnv } from './need'
import { Each, isLong, StateMark, toneOf } from './parts'

/** An environment in few words, for a line under its name. */
export function briefly(env: Env, state: State, world: World): string {
  const latest = env.latest
  switch (state) {
    case 'failing':
      return troubleOf(env, world.known(env.id))
    case 'back': {
      const h = world.back(env)
      return h ? cameBack(h) : WORD.back
    }
    case 'waits':
      return latest ? `#${latest.number} ${needsOf(latest)}` : WORD.waits
    case 'going':
      return isGoing(latest) ? `#${latest?.number} is going live` : 'Starting'
    case 'stopped':
      return env.status === 'deleting'
        ? 'Being deleted'
        : env.ownerOnly
          ? 'Stopped. Ask an owner of the team'
          : 'Stopped'
    case 'part':
      return partOf(world.known(env.id))
    case 'unread':
      return isUp(env) ? 'Up. Its requests aren’t counted now' : WORD.unread
    default:
      return WORD[state]
  }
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

/** How wide the side with every project is. */
export const TREE = 248
/** Every project and environment down the side: the next one is a tap away. */
export function Tree(props: {
  world: World
  hue: (id: string) => Hue
  selected: string
  /** Missing: the environment's own page opens. */
  onSelect?: (id: string) => void
}) {
  return (
    <Scroll width={TREE} testTag="tree">
      <Column gap={14} padding={[16, 8]}>
        <Each of={props.world.projects()} id={(p) => p.id} first={5} step={3}>
          {(project) => (
            <Column>
              <Row gap={8} align="center" padding={[4, 12]}>
                <StatusDot hue={props.hue(project().id)} />
                <Text role="smallStrong" maxLines={1}>
                  {project().name}
                </Text>
              </Row>
              <Each of={inOrder(project().envs)} id={(e) => e.id}>
                {(e) => (
                  <EnvRow
                    env={e()}
                    world={props.world}
                    selected={e().id === props.selected}
                    onPress={() => (props.onSelect ? props.onSelect(e().id) : openEnv(e()))}
                  />
                )}
              </Each>
            </Column>
          )}
        </Each>
      </Column>
    </Scroll>
  )
}
