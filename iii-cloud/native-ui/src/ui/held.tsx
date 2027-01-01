/**
 * What a version that waits asks for, answered here: a value for each secret
 * it lacks, then the same version again. A value is only in its field: it
 * leaves this screen's memory when it is sent, and is in no message.
 */

import { Button, Column, createMemo, For, Icon, iii, type JSX, Row, Show, Text } from '@iii-dev/native-ui'
import { giveKey, given, giveValue, isBusy, sendAgain, sendKey, versionKey, waitsFor } from '../actions'
import type { Deployment, Env } from '../model/api'
import { asksMore } from '../model/deploys'
import { missingOf } from '../model/needs'
import { asksYes } from '../model/up'
import { notFromHere } from '../model/words'
import { answerOf, FN, planAsk, useRead, useWait, type World } from '../store'
import { Field } from './field'
import { useKept } from './kept'
import { HoldButton, Small } from './parts'
import { openDeploy } from './version'

export function Value(props: {
  env: Env
  deployment: Deployment
  name: string
  world: World
  small?: boolean
  /** What else can be done, beside the button. */
  beside?: JSX.Element
}) {
  const [typed, setTyped] = useKept(`value ${props.deployment.id} ${props.name}`, '')
  const key = () => giveKey(props.deployment, props.name)
  const sending = () => isBusy(key())
  const give = () => {
    const value = typed()
    if (!value || sending() || waitsFor(key())) return
    // From here on only the call has it.
    setTyped('')
    void giveValue(props.env, props.deployment, props.name, value)
  }
  return (
    <Show when={props.world.can(FN.provide)} fallback={<CantGive many={false} />}>
      <Column gap={8}>
        <Field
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
            enabled={typed().length > 0 && iii.env.online && !waitsFor(key())}
            loading={sending()}
            a11yLabel={waitsFor(key()) ?? `Give ${props.name} its value`}
            onPress={give}
          >
            {waitsFor(key()) ?? 'Give the value'}
          </Button>
          {props.beside}
        </Row>
      </Column>
    </Show>
  )
}

/** The answer to a version that waits, in a card: its values, and the rest of it on its own page (ui/approve.tsx). */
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
  const full = () => left().length === 0 && given(d()).size > 0 && !!d().sha && !d().uploaded
  /** Once it has its values: whether it asks for more than that. */
  const plan = useRead(() => (full() ? planAsk(props.env, d().sha as string) : null))
  const waits = useWait(() => full() && answerOf(plan()) === undefined && d().id)
  /** A yes to something is given where all of it is said, and not from a card. */
  const more = () =>
    asksMore(d()) || (missing().length === 0 && given(d()).size === 0) || asksYes(plan().value ?? null).length > 0
  const canSend = () => full() && !more()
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
      <For each={asked()}>
        {(name, i) => (
          <Value
            env={props.env}
            deployment={d()}
            name={name}
            world={props.world}
            small={props.small}
            beside={i() === asked().length - 1 && !more() ? props.children : undefined}
          />
        )}
      </For>
      <Show when={!able() && left().length > 0}>
        <CantGive many={left().length > 1} />
      </Show>
      <Show when={asked().length === 0 || more()}>
        <Row gap={8} wrap>
          <Show when={more()}>
            <Button
              testTag={`review:${d().id}`}
              kind="primary"
              small={props.small}
              onPress={() => openDeploy(props.env, d().id)}
            >
              See what it asks
            </Button>
          </Show>
          <Show when={canSend()}>
            <HoldButton
              testTag={`send:${d().id}`}
              production={props.env.production}
              small={props.small}
              loading={isBusy(versionKey(props.env)) || waits()}
              looking={waitsFor(sendKey(props.env), versionKey(props.env))}
              what={[props.env, d(), plan().value ?? null]}
              send={sendAgain}
            >
              {`Send #${d().number} again`}
            </HoldButton>
          </Show>
          <Show when={!more()}>{props.children}</Show>
        </Row>
      </Show>
    </Column>
  )
}
const CantGive = (props: { many: boolean }) => (
  <Small testTag="cant-give">{notFromHere(`${props.many ? 'Their values' : 'Its value'} can’t be given`)}</Small>
)
/** How many fields at once: the others come as these are filled. */
const MOST = 5
