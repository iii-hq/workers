/**
 * At the wheel: a person has it, so an agent's clicks are refused until it is
 * given back. It is asked for again while the page is on screen, and ends by
 * itself when nobody asks: a phone that goes away never keeps a computer.
 */
import {
  type Accessor,
  Button,
  Card,
  Chip,
  createEffect,
  createMemo,
  createSignal,
  For,
  IconButton,
  iii,
  onCleanup,
  RemoteScreen,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { giveBack, takeWheel } from './actions'
import { FN, type Session, WIRE, why } from './model/api'
import { isSandbox, many, running } from './model/words'
import { actsOf, call, holds, iHold, lastAct, nameOf, now, OnScreen } from './store'
import { pointOf, regionOf } from './ui'

/** The hold is asked for this often; it lasts three times as long. */
const RENEW_MS = 10_000

/** `the sandbox`, `This Mac`: in the middle of a sentence. */
export const inWords = (s: Session): string =>
  isSandbox(s) && !s.name && nameOf(s) === 'Sandbox' ? 'the sandbox' : nameOf(s)

export interface Wheel {
  mine: Accessor<boolean>
  /** Somebody took it from this person, or it ended. */
  lost: Accessor<boolean>
  take: () => Promise<void>
  /** `0:42. Nobody else has clicked` */
  said: Accessor<string>
  time: Accessor<string>
  back: () => Promise<void>
}

/** Takes the wheel when `wanted` says so, keeps it while the page is on screen, and gives it back when it goes. */
export function useWheel(of: Accessor<Session | undefined>, wanted: Accessor<boolean> = () => true): Wheel {
  const place = useContext(OnScreen)
  const [lost, setLost] = createSignal(false)
  const mine = createMemo(() => {
    const s = of()
    return !!s && iHold(s)
  })
  const id = createMemo(() => of()?.session ?? '')
  const take = async () => {
    const s = untrack(of)
    if (s && (await takeWheel(s))) setLost(false)
  }
  // Somebody else has it now: this page stops asking, or the two would take it from each other for ever.
  createEffect((had: boolean) => {
    const has = mine()
    const s = untrack(of)
    if (had && !has && untrack(wanted) && s && holds(s)) setLost(true)
    return has
  }, false)
  createEffect(() => {
    if (!id() || !wanted() || lost() || !iii.env.visible || !iii.env.online || !place()) return
    void take()
    const timer = setInterval(() => void take(), RENEW_MS)
    onCleanup(() => clearInterval(timer))
  })
  const time = () => running(now() - (of()?.hold?.since ?? now()))
  const others = () => {
    const s = of()
    return s?.hold ? actsOf(s.computer).filter((a) => a.conversation && a.at >= (s.hold?.since ?? 0)).length : 0
  }
  return {
    mine,
    lost,
    take,
    time,
    said: () => `${time()}. ${others() ? `${many(others(), 'action')} of an agent since` : 'Nobody else has clicked'}`,
    back: async () => {
      const s = untrack(of)
      if (!s) return
      await giveBack(s)
      iii.ui.toast('Given back. It finds the screen as you left it.')
    },
  }
}

async function act(s: Session, payload: { action: string; keys?: string[]; text?: string }): Promise<boolean> {
  try {
    await call(FN.act, { session_id: s.session, ...payload }, 30_000)
    return true
  } catch (e) {
    iii.ui.toast(why(e), 'error')
    return false
  }
}
export const press = (s: Session, keys: string[]) => act(s, { action: 'press', keys })

/** The screen, in the hands of the person: a tap clicks, a drag moves the picture. */
export function Driven(props: {
  of: Session
  mine: boolean
  near: boolean
  weight?: number
  height?: number
  onNear?: (near: boolean) => void
}) {
  let said = 0
  return (
    <Card
      tone={props.mine ? 'accent' : 'default'}
      padding={2}
      weight={props.weight}
      height={props.height}
      testTag="wheel-frame"
    >
      <RemoteScreen
        testTag="wheel-screen"
        a11yLabel={`The screen of ${nameOf(props.of)}. A tap clicks there`}
        session={props.of.session}
        wire={WIRE}
        mode={props.mine ? 'interact' : 'view'}
        mobile={false}
        width={-1}
        weight={1}
        zoom
        region={props.near ? regionOf(lastAct(props.of)) : null}
        point={pointOf(lastAct(props.of))}
        placeholder="Waiting for its screen"
        onRegion={(_x, _y, w) => props.onNear?.(w < 1)}
        onError={(message) => {
          // A lost connection says it again and again.
          if (Date.now() - said < 5000) return
          said = Date.now()
          iii.ui.toast(message || 'The computer didn’t take that', 'error')
        }}
      />
    </Card>
  )
}

export const KEYS: readonly [id: string, face: string, name: string, key: string][] = [
  ['esc', 'esc', 'Escape', 'esc'],
  ['tab', 'tab', 'Tab', 'tab'],
  ['enter', 'enter', 'Enter', 'enter'],
  ['del', 'del', 'Delete', 'backspace'],
]
export const ARROWS = [
  ['left', 'arrow-left', 'Left'],
  ['up', 'arrow-up', 'Up'],
  ['down', 'arrow-down', 'Down'],
  ['right', 'arrow-right', 'Right'],
] as const

/** The keys a phone's keyboard doesn't have. */
export const KeyRow = (props: { of: Session; enabled: boolean }) => (
  <Row gap={6} align="center" testTag="keys">
    <For each={KEYS}>
      {([id, face, name, key]) => (
        <Button
          testTag={`key-${id}`}
          a11yLabel={name}
          kind="outline"
          small
          weight={1}
          enabled={props.enabled}
          onPress={() => void press(props.of, [key])}
        >
          {face}
        </Button>
      )}
    </For>
    <For each={ARROWS}>
      {([key, icon, name]) => (
        <IconButton
          testTag={`key-${key}`}
          icon={icon}
          label={name}
          enabled={props.enabled}
          onPress={() => void press(props.of, [key])}
        />
      )}
    </For>
  </Row>
)

const CHORDS = [
  ['copy', 'Copy', 'c'],
  ['paste', 'Paste', 'v'],
  ['undo', 'Undo', 'z'],
  ['select-all', 'Select all', 'a'],
  ['address', 'Address', 'l'],
  ['find', 'Find', 'f'],
  ['close-tab', 'Close tab', 'w'],
] as const
export type Chord = (typeof CHORDS)[number][0]

/** Two keys at once, as the computer's own system has them. */
export const chord = (s: Session, id: Chord): Promise<boolean> => {
  const key = CHORDS.find(([one]) => one === id)?.[2] ?? 'c'
  return press(s, [s.os.toLowerCase() === 'macos' ? 'cmd' : 'ctrl', key])
}

export const ChordRow = (props: { of: Session; enabled: boolean; padding?: number }) => (
  <Scroll axis="horizontal">
    <Row gap={8} padding={[0, props.padding ?? 0]}>
      <For each={CHORDS}>
        {([id, name]) => (
          <Chip testTag={`chord-${id}`} enabled={props.enabled} onPress={() => void chord(props.of, id)}>
            {name}
          </Chip>
        )}
      </For>
    </Row>
  </Scroll>
)

/** What is written here is typed there. It can be hidden while it is written, and it is kept nowhere. */
export function TypeField(props: { of: Session; enabled: boolean; placeholder?: string }) {
  const [text, setText] = createSignal('')
  const [hidden, setHidden] = createSignal(false)
  const [busy, setBusy] = createSignal(false)
  const send = async () => {
    const said = text()
    if (!said || busy() || !props.enabled) return
    setBusy(true)
    if (await act(props.of, { action: 'type', text: said })) setText('')
    setBusy(false)
  }
  return (
    <Row gap={8} align="center">
      <TextField
        testTag="text"
        a11yLabel={`Type on ${inWords(props.of)}`}
        weight={1}
        value={text()}
        placeholder={props.placeholder ?? `Type on ${inWords(props.of)}`}
        keyboard={hidden() ? 'password' : 'text'}
        imeAction="send"
        autocorrect={false}
        enabled={props.enabled}
        onChange={setText}
        onSubmit={() => void send()}
      />
      <IconButton
        testTag="hide"
        icon={hidden() ? 'eye-off' : 'eye'}
        label={hidden() ? 'Show what is written' : 'Hide what is written'}
        active={hidden()}
        onPress={() => setHidden(!hidden())}
      />
      <Button
        testTag="type"
        a11yLabel="Type it"
        kind="primary"
        icon="corner-down-left"
        loading={busy()}
        enabled={props.enabled && text() !== ''}
        onPress={() => void send()}
      />
    </Row>
  )
}

/** Why the person can't click, when they can't. */
export const NotYours = (props: { of: Session; wheel: Wheel }) => (
  <Show when={props.wheel.lost()}>
    <Row gap={12} align="center" testTag="lost">
      <Text weight={1} tone="attention">
        Somebody else took the wheel
      </Text>
      <Button testTag="take-again" small onPress={() => void props.wheel.take()}>
        Take it back
      </Button>
    </Row>
  </Show>
)
