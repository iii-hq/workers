/**
 * A value that isn't there yet, given in its place: made at random and seen
 * by nobody, copied from where it is without being shown, or typed. Where it
 * goes is production most of the time, so each of them is held there.
 */

import {
  type Accessor,
  Button,
  Column,
  createMemo,
  createSignal,
  iii,
  onCleanup,
  Row,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { isBusy } from '../actions'
import { GENERATE, type Give, give, SAVE, setKey } from '../actions-inside'
import type { Env } from '../model/api'
import { anyTextWorks, type Values } from '../model/values'
import { and } from '../model/words'
import { FN, useRead, valuesAsk, type World } from '../store'
import { HoldOr } from './give'
import { useKept } from './kept'

/** What a person has begun about one: how it is to be given, and what was typed. */
export interface Begun {
  typing: Accessor<boolean>
  setTyping: (on: boolean) => void
  typed: Accessor<string>
  setTyped: (text: string) => void
}
/** As `useDraft` for a value that is there, one for each that isn't: it goes when it is sent and when the page is left. */
export function useBegun(): (name: string) => Begun {
  const all = new Map<string, Begun>()
  onCleanup(() => {
    for (const b of all.values()) b.setTyped('')
  })
  return (name) => {
    const had = all.get(name)
    if (had) return had
    const [[typing, setTyping], [typed, setTyped]] = [createSignal(false), createSignal('')]
    const begun: Begun = { typing, setTyping, typed, setTyped }
    all.set(name, begun)
    return begun
  }
}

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
  /** The page's, where it draws this again in another place as it is turned. */
  begun?: Begun
}) {
  const [typing, setTyping] = props.begun
    ? [props.begun.typing, props.begun.setTyping]
    : useKept(`typing ${props.to.id} ${props.name}`, false)
  const [typed, setTyped] = props.begun
    ? [props.begun.typed, props.begun.setTyped]
    : useKept(`typed ${props.to.id} ${props.name}`, '')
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
  const busy = () => isBusy(setKey(props.to, props.name))
  const ready = () => !busy() && iii.env.online
  const may = () => props.world.can(SAVE) && there().value?.save === 'ok'
  const send = async (what: Give) => {
    // From here on only the call has it.
    setTyped('')
    if (await give(props.to, props.name, { set: false, at: null }, what)) {
      setTyping(false)
      props.onGiven?.()
    }
  }
  const type = () => {
    if (typed() && !busy()) void send({ how: 'typed', value: typed(), secret: true })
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
      <Row gap={8} wrap>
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
                  onDone={() => void send({ how: 'random' })}
                  text="Make one"
                />
              </Show>
              <Show when={from()}>
                {(e) => (
                  <HoldOr
                    testTag={`copy:${props.name}`}
                    env={props.to}
                    enabled={ready()}
                    onDone={() => void send({ how: 'copy', from: e() })}
                    text={`Copy ${e().name}’s`}
                  />
                )}
              </Show>
              <Button testTag={`type:${props.name}`} kind="outline" enabled={ready()} onPress={() => setTyping(true)}>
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
            onDone={type}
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
          <TextField
            testTag={`field:${props.name}`}
            a11yLabel={`The value of ${props.name} on ${props.to.name}`}
            keyboard="password"
            leadingIcon="lock"
            placeholder={`A value for ${props.to.name}`}
            imeAction="done"
            value={typed()}
            enabled={!busy()}
            onChange={setTyped}
          />
        </Show>
        <Ways />
      </Show>
    </Column>
  )
}
