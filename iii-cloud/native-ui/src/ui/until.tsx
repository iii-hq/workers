/** What has to be read before a page can say anything: until it is, and why it isn't. */

import {
  Button,
  Column,
  EmptyState,
  Icon,
  iii,
  type JSX,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
} from '@iii-dev/native-ui'
import type { Env } from '../model/api'
import { and, why } from '../model/words'
import { again, type Telling, useLost, type World } from '../store'

interface What {
  testTag: string
  icon: string
  title: string
}
/** Over a page: what of it couldn't be read, how old what is here is, and once more. */
export const Unread = (props: {
  testTag: string
  text: string
  at: number | null | undefined
  /** Among what a page has, and not over it from edge to edge. */
  inside?: boolean
  onAgain: () => void
}) => (
  <Row gap={12} align="center" padding={props.inside ? 0 : [8, 16]} testTag={props.testTag}>
    <Icon name="circle-alert" tone="warning" />
    <Column weight={1}>
      <Text role="smallStrong" maxLines={3}>
        {props.text}
      </Text>
      <Show when={props.at}>
        {(at) => (
          <Row gap={4}>
            <Text role="small" tone="muted">
              What is here was read
            </Text>
            <Timestamp at={at()} style="relative" role="small" tone="muted" />
          </Row>
        )}
      </Show>
    </Column>
    <Button testTag="again" small kind="outline" onPress={props.onAgain}>
      Try again
    </Button>
  </Row>
)
/** The parts of these environments that a page reads and couldn't for some minutes. */
export function LostOf(props: { world: World; envs: readonly Env[]; inside?: boolean } & Telling) {
  const lost = useLost(props.world, () => props.envs.map((e) => e.id), props)
  // Where the whole team can't be read that is said already, and why.
  const quiet = () => props.world.silent().some((s) => props.envs.some((e) => e.teamId === s.team.id))
  return (
    <Show when={!quiet() && iii.env.online && lost()}>
      {(l) => (
        <Unread
          testTag="lost"
          text={`Couldn’t read ${and(l().parts, 9)}`}
          at={l().at}
          inside={props.inside}
          onAgain={() => again((k) => k === 'handoffs' || props.envs.some((e) => k.includes(e.id)))}
        />
      )}
    </Show>
  )
}
/** Why it couldn't be read, and once more. */
export const Refused = (props: What & { error: unknown; text?: string; onAgain?: () => void }) => (
  <EmptyState
    testTag={props.testTag}
    icon={props.icon}
    title={props.title}
    description={props.text ?? `${why(props.error)}.`}
    actions={
      <Button testTag="retry" small enabled={iii.env.online} onPress={() => (props.onAgain ?? again)()}>
        Try again
      </Button>
    }
  />
)
export const Until = (props: What & { error: unknown; text?: string; over?: JSX.Element }) => (
  <Column weight={1}>
    <Show
      when={props.error}
      fallback={
        <Column padding={32} align="center">
          <Spinner />
        </Column>
      }
    >
      {props.over}
      <Refused {...props} />
    </Show>
  </Column>
)
