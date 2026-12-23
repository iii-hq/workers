/**
 * What a version that waits asks for, answered here: a value for each secret
 * it lacks, then the same version again. A value is only in its field: it
 * leaves this screen's memory when it is sent, and is in no message.
 */

import {
  Button,
  Column,
  createMemo,
  createSignal,
  For,
  Icon,
  iii,
  type JSX,
  onCleanup,
  Row,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { giveKey, given, giveValue, isBusy, sendAgain, sendKey } from '../actions'
import type { Deployment, Env } from '../model/api'
import { missingOf } from '../model/needs'
import { FN, type World } from '../store'
import { HoldButton } from './parts'

function Value(props: {
  env: Env
  deployment: Deployment
  name: string
  small?: boolean
  /** What else can be done, beside the button. */
  beside?: JSX.Element
}) {
  const [typed, setTyped] = createSignal('')
  onCleanup(() => setTyped(''))
  const sending = () => isBusy(giveKey(props.deployment, props.name))
  const give = () => {
    const value = typed()
    if (!value || sending()) return
    // From here on only the call has it.
    setTyped('')
    void giveValue(props.env, props.deployment, props.name, value)
  }
  return (
    <Column gap={8}>
      <TextField
        testTag={`value:${props.name}`}
        a11yLabel={`The value of ${props.name}`}
        keyboard="password"
        leadingIcon="key-round"
        placeholder={props.name}
        imeAction="done"
        value={typed()}
        enabled={!sending()}
        onChange={setTyped}
        onSubmit={give}
      />
      <Row gap={8} wrap>
        <Button
          testTag={`give:${props.name}`}
          kind="primary"
          small={props.small}
          enabled={typed().length > 0 && iii.env.online}
          loading={sending()}
          a11yLabel={`Give ${props.name} its value`}
          onPress={give}
        >
          Give the value
        </Button>
        {props.beside}
      </Row>
    </Column>
  )
}

/** The answer to a version that waits. */
export function Held(props: {
  env: Env
  deployment: Deployment
  world: World
  small?: boolean
  /** What else can be done about it: beside the last thing here. */
  children?: JSX.Element
}) {
  const d = () => props.deployment
  const missing = createMemo(() => missingOf(d()))
  const left = createMemo(() => missing().filter((name) => !given(d()).has(name)))
  const able = () => props.world.can(FN.provide)
  const asked = createMemo(() => (able() ? left().slice(0, MOST) : []))
  const canSend = () => !more() && left().length === 0 && given(d()).size > 0 && !!d().sha
  /** What it waits for besides values: an approval of what it makes, which has no screen here yet. */
  const more = () =>
    d().asks.some((a) => a.code !== 'SECRET_MISSING') || (missing().length === 0 && given(d()).size === 0)
  return (
    <Column gap={10} testTag={`held-by:${d().id}`}>
      <For each={[...given(d())]}>
        {(name) => (
          <Row gap={6} align="center" testTag={`has:${name}`}>
            <Icon name="circle-check" tone="success" size={16} />
            <Text role="small" maxLines={1} overflow="middle" weight={1}>
              {`${name} has its value`}
            </Text>
          </Row>
        )}
      </For>
      <Text role="small" tone="muted" visible={!able() && left().length > 0} testTag="cant-give">
        {`${left().length === 1 ? 'Its value' : 'Their values'} can’t be given from here: the iii-cloud worker on this computer is too old for it.`}
      </Text>
      <For each={asked()}>
        {(name, i) => (
          <Value
            env={props.env}
            deployment={d()}
            name={name}
            small={props.small}
            beside={i() === asked().length - 1 && !more() ? props.children : undefined}
          />
        )}
      </For>
      <Show when={more()}>
        <Text role="small" tone="muted" testTag="approve">
          It asks for an approval, and that has no screen here yet. It is on the iii cloud page of this computer’s iii.
        </Text>
      </Show>
      <Show when={asked().length === 0 || more()}>
        <Row gap={8} wrap>
          <Show when={canSend()}>
            <HoldButton
              testTag={`send:${d().id}`}
              production={props.env.production}
              small={props.small}
              loading={isBusy(sendKey(props.env))}
              onHeld={() => void sendAgain(props.env, d())}
            >
              {`Send #${d().number} again`}
            </HoldButton>
          </Show>
          {props.children}
        </Row>
      </Show>
    </Column>
  )
}
/** How many fields at once: the others come as these are filled. */
const MOST = 5
