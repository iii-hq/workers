/**
 * A value that isn't there yet, given in its place: made at random and seen
 * by nobody, copied from where it is without being shown, or typed. Where it
 * goes is production most of the time, so each of them is held there.
 */

import { Button, Column, createMemo, iii, Row, Show, Text } from '@iii-dev/native-ui'
import { isBusy, waitsFor } from '../actions'
import { GENERATE, type Give, give, SAVE, setKey } from '../actions-inside'
import type { Env } from '../model/api'
import { anyTextWorks, type Values } from '../model/values'
import { and } from '../model/words'
import { FN, useRead, valuesAsk, type World } from '../store'
import { Field, usePressed } from './field'
import { HoldOr } from './give'
import { useKept } from './kept'

export function Lack(props: {
  name: string
  readers: readonly string[]
  to: Env
  /** Where the code that needs it comes from: most of the time it has one. */
  from?: Env
  /** Without `from`: any of these may have one. */
  envs?: readonly Env[]
  world: World
  onGiven?: () => void
  /** The ways to give it stand beside its name. */
  wide?: boolean
}) {
  const [typing, setTyping] = useKept(`typing ${props.to.id} ${props.name}`, false)
  const [typed, setTyped] = useKept(`typed ${props.to.id} ${props.name}`, '')
  const readable = () => props.world.can(FN.values)
  const there = useRead<Values>(() => (readable() ? valuesAsk(props.to) : null))
  const source = useRead<Values>(() => (readable() && props.from ? valuesAsk(props.from) : null))
  const known = () => there().value?.values.find((v) => v.name === props.name)
  /** `to` may not know the name yet: then what is set where the code comes from is what can be copied. */
  const from = createMemo((): Env | null => {
    const [k, f] = [known(), props.from]
    if (k) return (f ? [f] : (props.envs ?? [])).find((e) => k.copies.includes(e.id)) ?? null
    return f && source().value?.values.some((v) => v.name === props.name && v.had === 'set') ? f : null
  })
  const { press, pressed } = usePressed()
  const type = () => {
    press()
    setTyping(true)
  }
  const waits = () => waitsFor(setKey(props.to, props.name))
  const busy = () => isBusy(setKey(props.to, props.name))
  const ready = () => !busy() && !waits() && iii.env.online
  const may = () => props.world.can(SAVE) && there().value?.save === 'ok'
  const send: typeof give = (...of) => {
    // From here on only the call has it.
    setTyped('')
    return give(...of)
  }
  const asGiven = (what: Give) => [props.to, props.name, { set: false, at: null }, what] as const
  const given = (done: boolean | null) => {
    if (!done) return
    setTyping(false)
    props.onGiven?.()
  }
  const readers = () => (props.readers.length ? props.readers : (known()?.readers ?? []))
  /** A worker's name keeps its letters, so it never begins the sentence. */
  const says = () =>
    `${readers().length ? `Read by ${and(readers(), 3)}. ` : ''}None in ${props.to.name}${from() ? `, one in ${from()?.name}` : ''}.`
  const Ways = () => (
    <Show
      when={may()}
      fallback={
        <Show when={there().value || there().error || !readable()}>
          <Text role="small" tone="attention" testTag={`cant-give:${props.name}`}>
            {props.world.can(SAVE) && there().value
              ? `Only an owner or an admin gives ${props.to.name} a value. Ask an owner of the team.`
              : 'It can’t be given from here now.'}
          </Text>
        </Show>
      }
    >
      <Row gap={8} wrap weight={beside() ? 1 : undefined} justify={beside() ? 'end' : undefined}>
        <Show
          when={typing()}
          fallback={
            <>
              <Show when={props.world.can(GENERATE) && anyTextWorks(props.name)}>
                <HoldOr
                  testTag={`make:${props.name}`}
                  env={props.to}
                  enabled={ready()}
                  loading={busy()}
                  looking={waits()}
                  what={asGiven({ how: 'random' })}
                  send={send}
                  onSent={given}
                  text="Make one"
                />
              </Show>
              <Show when={from()}>
                {(e) => (
                  <HoldOr
                    testTag={`copy:${props.name}`}
                    env={props.to}
                    enabled={ready()}
                    what={asGiven({ how: 'copy', from: e() })}
                    send={send}
                    onSent={given}
                    text={`Copy ${e().name}’s`}
                  />
                )}
              </Show>
              <Button testTag={`type:${props.name}`} kind="outline" enabled={ready()} onPress={type}>
                Type it
              </Button>
            </>
          }
        >
          <HoldOr
            testTag={`set:${props.name}`}
            env={props.to}
            primary
            enabled={typed().length > 0 && ready()}
            loading={busy()}
            looking={waits()}
            what={asGiven({ how: 'typed', value: typed(), secret: true })}
            send={send}
            onSent={given}
            text="Set it"
          />
          <Button
            testTag={`back:${props.name}`}
            kind="ghost"
            onPress={() => {
              setTyped('')
              setTyping(false)
            }}
          >
            Another way
          </Button>
        </Show>
      </Row>
    </Show>
  )
  const Typed = () => {
    const cursor = pressed()
    return (
      <Field
        testTag={`field:${props.name}`}
        a11yLabel={`The value of ${props.name} on ${props.to.name}`}
        keyboard="password"
        leadingIcon="lock"
        placeholder={`A value for ${props.to.name}`}
        imeAction="done"
        autofocus={cursor}
        value={typed()}
        enabled={!busy()}
        onChange={setTyped}
      />
    )
  }
  /** Beside its name there is room for the ways, not for a field. */
  const beside = () => props.wide && may() && !typing()
  return (
    <Column gap={10} testTag={`lack:${props.name}`}>
      <Row gap={16} align="center">
        <Column gap={2} weight={1}>
          <Text role="code" maxLines={2} overflow="middle">
            {props.name}
          </Text>
          <Text role="small" tone="muted" maxLines={3}>
            {says()}
          </Text>
        </Column>
        <Show when={beside()}>
          <Ways />
        </Show>
      </Row>
      <Show when={!beside()}>
        <Show when={may() && typing()}>
          <Typed />
        </Show>
        <Ways />
      </Show>
    </Column>
  )
}
