/**
 * At the wheel: a person has it, so everybody else's clicks are refused until
 * it is given back. It is renewed while the page is on screen, and ends by
 * itself when nobody renews it: a phone that goes away never keeps a computer.
 */
import {
  type Accessor,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  IconButton,
  iii,
  type JsonObject,
  on,
  onCleanup,
  type PicturePoint,
  RemoteScreen,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { askWheel, giveBack, push } from './actions'
import { box, canPad, controls, fits, keys, known, setTrackpad, showControls, trackpad } from './device'
import { AT_POINTER, driveWire, FN, readPointer, type Session, why } from './model/api'
import { type Chord, faceOf, iconOf, isCap, keysOf, markOf, saidOf, tagOf } from './model/keys'
import { isSandbox, readable, running } from './model/words'
import { call, holder, holds, iHold, loadSessions, nameOf, now, OnScreen, session } from './store'
import { pointOn, REACTION_MS, type View } from './ui'

/** The hold is asked for this often; it lasts three times as long. */
const RENEW_MS = 10_000

/** `the sandbox`, `This Mac`: in the middle of a sentence. */
export const inWords = (s: Session): string =>
  isSandbox(s) && !s.name && nameOf(s) === 'Sandbox' ? 'the sandbox' : nameOf(s)

export interface Wheel {
  mine: Accessor<boolean>
  /** Something else has it: it took it, or had it first. Nothing is taken from it until the person says so. */
  lost: Accessor<boolean>
  /** From whoever has it. */
  take: () => void
  /** `0:42. No agent of a chat can click or look`, for a header with room for it. */
  said: Accessor<string>
  /** `0:42`: a phone's header would cut the rest, so it stands under the field there. */
  brief: Accessor<string>
  time: Accessor<string>
  /** Gives back what this page has; of somebody else's there is nothing to give. */
  back: () => Promise<void>
  /** What the button that ends it says. */
  end: Accessor<string>
}

/** How many pages have the wheel of a session on them: only the screen lies over the page it was opened from. */
const wheels = new Map<string, number>()

/**
 * One more page has the wheel of `id`, until it calls what this answers: the
 * last one gives it back. `asked`: it may have asked and not know the answer.
 */
function atTheWheel(id: string, asked = () => false): () => void {
  wheels.set(id, (wheels.get(id) ?? 0) + 1)
  return () =>
    // A phone that is turned has another page in the place of this one, right after it.
    void Promise.resolve().then(() => {
      const left = (wheels.get(id) ?? 1) - 1
      wheels.set(id, left)
      // By its id: what the page looks at may be another one by now.
      const now = untrack(() => session(id))
      if (!left && now && (iHold(now) || (asked() && !holds(now)))) void giveBack(now)
    })
}

/** A page that takes a moment to open (ms). */
const OPENS_MS = 2_000
/** Goes on with the wheel on a page of its own. */
export function moveWheel(id: string): void {
  setTimeout(atTheWheel(id), OPENS_MS)
  push('wheel', { session: id })
}

/**
 * Takes the wheel once, when `wanted` says so, and goes on with it while the
 * page is on screen. Whoever lost it, to somebody else or because their device
 * was away, takes it again with a press of their own. `over`: since when
 * somebody else has it whom the person said to take it from.
 */
export function useWheel(of: Accessor<Session | undefined>, wanted: Accessor<boolean> = () => true, over = 0): Wheel {
  const place = useContext(OnScreen)
  /** A yes that stays a yes asks for nothing anew. */
  const want = createMemo(() => wanted())
  let from = over
  const theirs = () => {
    const s = of()
    return !!s && holds(s) && !iHold(s) && s.hold?.since !== from
  }
  const [lost, setLost] = createSignal(untrack(theirs))
  const mine = createMemo(() => {
    const s = of()
    return !!s && iHold(s)
  })
  const id = createMemo(() => of()?.session ?? '')
  /** It is had, or was: it is only renewed from then on. */
  let had = untrack(mine)
  /** The person gives it back. */
  let leaving = false
  /** The session this page asked for: its answer may still be on the way when the person leaves. */
  let asked = ''
  const ask = async (still: () => boolean) => {
    if (!had) {
      // What is known may be from before the connection was lost.
      if (!(await loadSessions()) || !still()) return
      if (untrack(theirs)) return void setLost(true)
    }
    const s = untrack(of)
    if (!s) return
    asked = s.session
    const got = await askWheel(s, had)
    if (got) had = true
    else if (got === false && still()) setLost(true)
  }
  // It ended, or somebody else has it: this page stops asking, or two would take it from each other for ever.
  createEffect((before: boolean) => {
    const has = mine()
    if (has) had = true
    if (before && !has && !leaving && untrack(want)) setLost(true)
    return has
  }, untrack(mine))
  createEffect(() => {
    if (!id() || !want() || lost() || !iii.env.visible || !iii.env.online || !place()) return
    let gone = false
    const still = () => !gone
    void ask(still)
    const timer = setInterval(() => void ask(still), RENEW_MS)
    onCleanup(() => {
      gone = true
      clearInterval(timer)
    })
  })
  // Whoever leaves the page leaves the wheel, and not half a minute later.
  createEffect(() => {
    const s = untrack(of)
    if (!id() || !want() || !s) return
    onCleanup(atTheWheel(s.session, () => asked === s.session))
  })
  const time = () => running(now() - (of()?.hold?.since ?? now()))
  return {
    mine,
    lost,
    take: () => {
      from = untrack(of)?.hold?.since ?? 0
      had = untrack(mine)
      leaving = false
      setLost(false)
    },
    time,
    // Without a connection it can't be asked for again, and ends by itself.
    said: () => `${time()}. ${iii.env.online ? NO_AGENT : 'Not connected'}`,
    brief: () => (iii.env.online ? time() : `${time()}. Not connected`),
    back: async () => {
      const s = untrack(of)
      if (!s || !untrack(mine)) return
      leaving = true
      await giveBack(s)
      iii.ui.toast('Given back. It finds the screen as you left it.')
    },
    end: () => (lost() ? 'Leave' : 'Give it back'),
  }
}

interface Does {
  action: string
  keys?: string[]
  text?: string
  at_pointer?: true
  pointer_px?: [number, number]
}
/** What the worker answered; null when it did nothing, and the person was told why. */
async function act(s: Session, payload: Does): Promise<JsonObject | null> {
  try {
    const asked = { session_id: s.session, holder: await holder.ready(), ...payload }
    const done = (await call(FN.act, asked, 30_000)) as JsonObject | null
    if (done?.ok !== true) throw new Error('The computer didn’t do it')
    return done
  } catch (e) {
    iii.ui.toast(why(e), 'error')
    return null
  }
}
/** Presses it as the computer's own system has it. */
export const press = (s: Session, chord: Chord) => act(s, { action: 'press', keys: keysOf(chord, s.os) })

/** Something is being written here: on a phone, half of the screen is a keyboard now. */
const [writing, setWriting] = createSignal(false)
/** A keyboard takes this long to go away again (ms). */
const KEYBOARD_MS = 600

/** `s` takes the shape of the screen it is driven from. */
export const fitting = (s: Session): boolean => s.resizable && known() && fits()

/** Where the pointer of `s` is while the picture is a trackpad: the worker keeps it, and says so as it moves. */
function usePointer(of: Accessor<Session>, on: Accessor<boolean>, view: View): Accessor<PicturePoint | null> {
  const [spot, setSpot] = createSignal<PicturePoint | null>(null)
  const id = createMemo(() => of().session)
  createEffect(() => {
    const session = id()
    setSpot(null)
    if (!on()) return
    let [last, gone] = [0, false]
    const heard = (said: unknown) => {
      const pointer = readPointer(said)
      if (gone || pointer?.session !== session || pointer.moves < last) return
      last = pointer.moves
      setSpot({ x: pointer.x, y: pointer.y, hue: 'blue' })
      view.along(pointer.x, pointer.y)
    }
    const stop = iii.on(FN.onPointer, { filters: { 'input.session_id': { $eq: session } } }, heard)
    // A push of nothing: the answer is where it is now. The worker may not know yet that somebody listens.
    void act(untrack(of), { action: 'move', pointer_px: [0, 0] }).then((done) => heard(done?.pointer))
    onCleanup(() => {
      gone = true
      stop()
    })
  })
  return spot
}

/** The screen, in the hands of the person: a tap clicks, a drag moves the picture; or the picture is a trackpad. */
export function Driven(props: { of: Session; mine: boolean; view: View; weight?: number; height?: number }) {
  let said = 0
  // Not the shape of what a keyboard leaves of this one: it keeps the one it has.
  const shape = createMemo(() => props.mine && fitting(props.of) && !writing())
  const pad = createMemo(() => props.mine && trackpad())
  // Not only while it is theirs: another wire starts the live picture anew.
  const wire = createMemo(() => driveWire(holder.mine(), { fits: shape(), pad: trackpad() }))
  // The second tap on "Take control" is not a click on the screen that came under it.
  const [open, setOpen] = createSignal(false)
  createEffect(() => {
    if (!props.mine) {
      setOpen(false)
      return
    }
    const timer = setTimeout(() => setOpen(true), REACTION_MS)
    onCleanup(() => clearTimeout(timer))
  })
  const held = () => {
    if (open()) void act(props.of, { action: 'right_click', ...AT_POINTER })
  }
  const pointer = usePointer(
    () => props.of,
    () => pad() && open(),
    untrack(() => props.view),
  )
  return (
    <Card
      tone={props.mine ? 'accent' : 'default'}
      padding={2}
      weight={props.weight}
      height={props.height}
      testTag="wheel-frame"
    >
      {/* Anew for another computer, also one opened with the number of one that is gone: nobody shows
          the old one's screen any more. */}
      <Show when={props.of.computer} keyed>
        <RemoteScreen
          testTag="wheel-screen"
          a11yLabel={`The screen of ${nameOf(props.of)}. A tap clicks ${pad() ? 'where the pointer is' : 'there'}`}
          session={props.of.session}
          wire={wire()}
          mode={open() ? 'interact' : 'view'}
          mobile={false}
          width={-1}
          weight={1}
          zoom={!pad()}
          region={props.view.region()}
          point={pad() ? pointer() : pointOn(props.of)}
          placeholder="Waiting for its screen"
          onRegion={(x, y, w, h) => props.view.moved(x, y, w, h)}
          // Asked for only then: where it is, a slow press is no tap any more.
          onLongPress={pad() ? held : undefined}
          onError={(message) => {
            // A lost connection says it again and again.
            if (Date.now() - said < 5000) return
            said = Date.now()
            iii.ui.toast(message || 'The computer didn’t take that', 'error')
          }}
        />
      </Show>
    </Card>
  )
}

/** One of the person's keys, of a size with those beside it: on a phone, or `wide` in a column at the side. */
export const Key = (props: { of: Session; chord: Chord; enabled: boolean; width?: number; weight?: number }) => (
  <Show
    when={iconOf(props.chord)}
    fallback={
      <Button
        testTag={tagOf(props.chord)}
        a11yLabel={saidOf(props.chord)}
        kind="outline"
        small
        icon={markOf(props.chord)}
        width={props.width}
        weight={props.weight}
        enabled={props.enabled}
        onPress={() => void press(props.of, props.chord)}
      >
        {markOf(props.chord) ? undefined : faceOf(props.chord)}
      </Button>
    }
  >
    {(icon) => (
      <IconButton
        testTag={tagOf(props.chord)}
        icon={icon()}
        label={saidOf(props.chord)}
        enabled={props.enabled}
        onPress={() => void press(props.of, props.chord)}
      />
    )}
  </Show>
)

/** What the iii app's own small button, its icon button and the gap between two take. */
const [AROUND_FACE, LETTER, ICON_KEY, KEY_GAP] = [20, 7.2, 36, 6]
/** They share the line as long as the longest word on them stays whole; more of them are a line one pushes. */
function shareLine(caps: readonly Chord[], width: number): boolean {
  const words = caps.filter((chord) => !iconOf(chord))
  const widest = Math.max(0, ...words.map((chord) => (markOf(chord) ? 0 : faceOf(chord).length * LETTER)))
  const icons = (caps.length - words.length) * ICON_KEY
  return words.length * (AROUND_FACE + widest) + icons + (caps.length - 1) * KEY_GAP <= width
}

/** The single keys. `width`: the room they have, when it isn't the phone's. */
export const KeyRow = (props: { of: Session; enabled: boolean; width?: number }) => {
  const caps = createMemo(() => keys().filter(isCap))
  const shared = createMemo(() => shareLine(caps(), props.width ?? box().width - 2 * 16))
  return (
    <Show when={caps().length}>
      <Show
        when={!shared()}
        fallback={
          <Row gap={KEY_GAP} align="center" testTag="keys">
            <For each={caps()}>
              {(chord) => (
                <Key of={props.of} chord={chord} enabled={props.enabled} weight={iconOf(chord) ? undefined : 1} />
              )}
            </For>
          </Row>
        }
      >
        <Scroll axis="horizontal" testTag="keys">
          <Row gap={KEY_GAP} align="center">
            <For each={caps()}>
              {(chord) => (
                <Key of={props.of} chord={chord} enabled={props.enabled} width={markOf(chord) ? 44 : undefined} />
              )}
            </For>
          </Row>
        </Scroll>
      </Show>
    </Show>
  )
}

export const chooseKeys = (s: Session): void => push('keys', { session: s.session })

/** The ones that are words, and the way to choose others. */
export const ChordRow = (props: { of: Session; enabled: boolean }) => (
  <Row gap={8} align="center">
    <Scroll axis="horizontal" weight={1}>
      <Row gap={8} align="center">
        <For each={keys().filter((chord) => !isCap(chord))}>
          {(chord) => (
            <Chip testTag={tagOf(chord)} enabled={props.enabled} onPress={() => void press(props.of, chord)}>
              {faceOf(chord)}
            </Chip>
          )}
        </For>
      </Row>
    </Scroll>
    <IconButton testTag="keys-edit" icon="pencil" label="Choose your keys" onPress={() => chooseKeys(props.of)} />
  </Row>
)

const toggleControls = () => showControls(!controls())
const controlsSaid = () => (controls() ? 'Hide the keys' : 'Show the keys')
/** Puts the keys away, or shows them again: the picture has their room meanwhile, also the next time. */
export const ControlsButton = () => (
  <IconButton
    testTag="controls"
    icon={controls() ? 'panel-bottom' : 'command'}
    label={controlsSaid()}
    active={controls()}
    onPress={toggleControls}
  />
)
/** The same with its word, where there is room for it. */
export const KeysButton = () => (
  <Button
    testTag="controls"
    kind="outline"
    icon={controls() ? 'chevron-down' : 'chevron-up'}
    a11yLabel={controlsSaid()}
    onPress={toggleControls}
  >
    Keys
  </Button>
)

/** How a trackpad works is said once: what says it lies over the buttons for a while. */
let explained = false

/** The picture as a trackpad, or as the screen itself: it takes no room of its own. */
export const PadButton = () => (
  <Show when={canPad()}>
    <IconButton
      testTag="trackpad"
      icon="mouse-pointer-click"
      label={trackpad() ? 'Click where you tap' : 'Use the screen as a trackpad'}
      active={trackpad()}
      onPress={() => {
        setTrackpad(!trackpad())
        if (!trackpad() || explained) return
        explained = true
        iii.ui.toast('Drag to move the pointer, tap to click, hold to right-click')
      }}
    />
  </Show>
)

/** Of an address without encryption. */
export const READABLE = 'The way there isn’t encrypted: what you type can be read on that network.'

/** Of any computer: a hold keeps out chats, and nothing tells the app from a program (the README's "What it can't do"). */
export const WATCHED = 'A program on the computer that runs iii can still watch.'

/** What the wheel does keep out. */
const NO_AGENT = 'No agent of a chat can click or look'

/** What is written here is typed there. It is hidden until the person shows it, and it is kept nowhere. */
export function TypeField(props: {
  of: Session
  enabled: boolean
  placeholder?: string
  /** The page's header says already whom the wheel keeps out. */
  told?: boolean
}) {
  const [text, setText] = createSignal('')
  // A password is the likely thing: nobody beside the person reads it before they say so.
  const [hidden, setHidden] = createSignal(true)
  const [busy, setBusy] = createSignal(false)
  let away: ReturnType<typeof setTimeout> | undefined
  const focused = (here: boolean) => {
    clearTimeout(away)
    // A computer's own keyboard takes no room.
    if (here) setWriting(iii.env.platform !== 'macos')
    else away = setTimeout(() => setWriting(false), KEYBOARD_MS)
  }
  onCleanup(() => focused(false))
  // Written for one computer: never typed on the next one, and kept through news of the same one.
  createEffect(
    on(
      createMemo(() => props.of.computer),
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
    <Column gap={4}>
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
          onFocus={(here: boolean) => focused(here)}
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
      <Text role="small" tone="attention" visible={readable(props.of.endpoint)} testTag="readable">
        {READABLE}
      </Text>
      {/* Before a password is written here, not once it was. */}
      <Text role="small" tone="muted" testTag="watched">
        {props.told ? WATCHED : `${NO_AGENT}. ${WATCHED}`}
      </Text>
    </Column>
  )
}

/** Why the person can't click, when they can't. */
export const NotYours = (props: { of: Session; wheel: Wheel }) => (
  <Show when={props.wheel.lost()}>
    <Row gap={12} align="center" testTag="lost">
      <Text weight={1} tone="attention" testTag="lost-text">
        {holds(props.of) ? 'Something else took control' : 'Nobody is in control now'}
      </Text>
      <Button testTag="take-again" small onPress={() => props.wheel.take()}>
        {holds(props.of) ? 'Take it over' : 'Take it'}
      </Button>
    </Row>
  </Show>
)
