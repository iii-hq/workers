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
  on,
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
import { isSandbox, running } from './model/words'
import { call, holds, iHold, lastPlaced, nameOf, now, OnScreen, session } from './store'
import { pointOf, REACTION_MS, type View } from './ui'

/** The hold is asked for this often; it lasts three times as long. */
const RENEW_MS = 10_000

/** `the sandbox`, `This Mac`: in the middle of a sentence. */
export const inWords = (s: Session): string =>
  isSandbox(s) && !s.name && nameOf(s) === 'Sandbox' ? 'the sandbox' : nameOf(s)

export interface Wheel {
  mine: Accessor<boolean>
  /** Somebody else has it: they took it, or had it first. Nothing is taken from them until the person says so. */
  lost: Accessor<boolean>
  /** From whoever has it. */
  take: () => void
  /** `0:42. No agent can click` */
  said: Accessor<string>
  time: Accessor<string>
  /** Gives back what this page has; of somebody else's there is nothing to give. */
  back: () => Promise<void>
  /** What the button that ends it says. */
  end: Accessor<string>
}

/** How many pages have the wheel of a session on them: only the screen lies over the page it was opened from. */
const wheels = new Map<string, number>()

/**
 * Takes the wheel when `wanted` says so and keeps it while the page is on
 * screen. `over`: since when somebody else has it whom the person said to
 * take it from.
 */
export function useWheel(of: Accessor<Session | undefined>, wanted: Accessor<boolean> = () => true, over = 0): Wheel {
  const place = useContext(OnScreen)
  /** A yes that stays a yes asks for nothing anew. */
  const want = createMemo(() => wanted())
  const theirs = () => {
    const s = of()
    return !!s && holds(s) && !iHold(s) && s.hold?.since !== over
  }
  const [lost, setLost] = createSignal(untrack(theirs))
  const mine = createMemo(() => {
    const s = of()
    return !!s && iHold(s)
  })
  const id = createMemo(() => of()?.session ?? '')
  /** The session this page asked for: its answer may still be on the way when the person leaves. */
  let asked = ''
  const ask = () => {
    const s = untrack(of)
    if (!s) return
    asked = s.session
    void takeWheel(s)
  }
  // Somebody else has it now: this page stops asking, or the two would take it from each other for ever.
  createEffect((had: boolean) => {
    const has = mine()
    const s = untrack(of)
    if (had && !has && untrack(want) && s && holds(s)) setLost(true)
    return has
  }, false)
  createEffect(() => {
    if (!id() || !want() || lost() || !iii.env.visible || !iii.env.online || !place()) return
    ask()
    const timer = setInterval(ask, RENEW_MS)
    onCleanup(() => clearInterval(timer))
  })
  // Whoever leaves the page leaves the wheel, and not half a minute later.
  createEffect(() => {
    const s = untrack(of)
    if (!id() || !want() || !s) return
    wheels.set(s.session, (wheels.get(s.session) ?? 0) + 1)
    onCleanup(() => {
      const left = (wheels.get(s.session) ?? 1) - 1
      wheels.set(s.session, left)
      // By its id: what the page looks at may be another one by now.
      const theirs = untrack(() => session(s.session))
      if (!left && theirs && (iHold(theirs) || (asked === s.session && !holds(theirs)))) void giveBack(theirs)
    })
  })
  const time = () => running(now() - (of()?.hold?.since ?? now()))
  return {
    mine,
    lost,
    take: () => setLost(false),
    time,
    // Without a connection it can't be asked for again, and ends by itself.
    said: () => `${time()}. ${iii.env.online ? 'No agent can click' : 'Not connected'}`,
    back: async () => {
      const s = untrack(of)
      if (!s || !untrack(mine)) return
      await giveBack(s)
      iii.ui.toast('Given back. It finds the screen as you left it.')
    },
    end: () => (lost() ? 'Leave' : 'Give it back'),
  }
}

async function act(s: Session, payload: { action: string; keys?: string[]; text?: string }): Promise<boolean> {
  try {
    const done = (await call(FN.act, { session_id: s.session, ...payload }, 30_000)) as { ok?: unknown } | null
    if (done?.ok !== true) throw new Error('The computer didn’t do it')
    return true
  } catch (e) {
    iii.ui.toast(why(e), 'error')
    return false
  }
}
export const press = (s: Session, keys: string[]) => act(s, { action: 'press', keys })

/** The screen, in the hands of the person: a tap clicks, a drag moves the picture. */
export function Driven(props: { of: Session; mine: boolean; view: View; weight?: number; height?: number }) {
  let said = 0
  // The second tap on "Take the wheel" is not a click on the screen that came under it.
  const [open, setOpen] = createSignal(false)
  createEffect(() => {
    if (!props.mine) {
      setOpen(false)
      return
    }
    const timer = setTimeout(() => setOpen(true), REACTION_MS)
    onCleanup(() => clearTimeout(timer))
  })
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
        mode={open() ? 'interact' : 'view'}
        mobile={false}
        width={-1}
        weight={1}
        zoom
        region={props.view.region()}
        point={pointOf(lastPlaced(props.of))}
        placeholder="Waiting for its screen"
        onRegion={(x, y, w, h) => props.view.moved(x, y, w, h)}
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

/** What is written here is typed there. It is hidden until the person shows it, and it is kept nowhere. */
export function TypeField(props: { of: Session; enabled: boolean; placeholder?: string }) {
  const [text, setText] = createSignal('')
  // A password is the likely thing: nobody beside the person reads it before they say so.
  const [hidden, setHidden] = createSignal(true)
  const [busy, setBusy] = createSignal(false)
  // Written for one computer: never typed on the next one.
  createEffect(
    on(
      () => props.of.computer,
      () => setText(''),
      { defer: true },
    ),
  )
  const send = async () => {
    const said = text()
    if (!said || busy() || !props.enabled) return
    setBusy(true)
    if ((await act(props.of, { action: 'type', text: said })) && text() === said) setText('')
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
      <Text weight={1} tone="attention" testTag="lost-text">
        {holds(props.of) ? 'Somebody else has the wheel' : 'Nobody has the wheel now'}
      </Text>
      <Button testTag="take-again" small onPress={() => props.wheel.take()}>
        {holds(props.of) ? 'Take it from them' : 'Take it'}
      </Button>
    </Row>
  </Show>
)
