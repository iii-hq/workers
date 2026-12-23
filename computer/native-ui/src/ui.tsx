/** The pieces the pages and the widgets share. */
import {
  type Accessor,
  Button,
  Card,
  Column,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  IconButton,
  Image,
  iii,
  type JSX,
  type JsonObject,
  ListRow,
  type NodeRef,
  on,
  type PicturePoint,
  type PictureRegion,
  RemoteScreen,
  Row,
  regionAround,
  Show,
  Spinner,
  StatusDot,
  Text,
  Timestamp,
  type Tone,
  untrack,
} from '@iii-dev/native-ui'
import { menu } from './actions'
import { box, isLow, readDevice } from './device'
import { type Group, NEAR_IT, triedText } from './model/acts'
import { type Act, fileOf, type Picture, type Session, WATCH } from './model/api'
import { actTitle, ago, asks, outcome, outcomeOn, sizeOf, spotOf, verb, wentNowhere, works } from './model/words'
import {
  holds,
  iHold,
  inUse,
  keeps,
  lastAct,
  lastPlaced,
  load,
  loadError,
  machineOf,
  nameOf,
  now,
  OnScreen,
  sameList,
  stuck,
  useComputers,
  usePlace,
  useTask,
} from './store'

/** A page of the app: it follows the worker, and what is in it knows when another page covers it. */
export const screen = (View: Component<{ params: JsonObject }>) => (props: { params: JsonObject }) => {
  useComputers()
  // Before the first page that is laid out by it opens.
  void readDevice()
  return (
    <OnScreen.Provider value={usePlace()}>
      <View params={props.params} />
    </OnScreen.Provider>
  )
}

export const isWide = (): boolean => iii.env.windowClass === 'wide' && !isLow()
/** A phone on its side. */
export const isLying = (): boolean => isLow() && box().width > box().height
/** Room for a third column beside the screen. */
export const isRoomy = (): boolean => isWide() && iii.env.width >= 1080
/** A page to fill in: on a wide window a column in the middle, not lines from side to side. */
const MIDDLE = 600
export const Middle = (props: { children: JSX.Element }) => (
  <Column weight={1} align="center">
    <Column weight={1} width={isWide() ? Math.min(MIDDLE, iii.env.width) : -1}>
      {props.children}
    </Column>
  </Column>
)

/** How far from the edge a page's own pieces start; a row brings it along. */
export const SIDE = 16

/** A small heading over a part of a page, with a few words at its end. What is under it reaches the edges, as rows do. */
export function Section(props: {
  title: string
  aside?: JSX.Element
  testTag?: string
  side?: number
  children?: JSX.Element
}) {
  return (
    <Column gap={8} testTag={props.testTag}>
      <Row gap={12} align="center" padding={[0, props.side ?? SIDE]}>
        <Text role="micro" tone="muted" maxLines={1} weight={1} testTag={props.testTag && `${props.testTag}-title`}>
          {props.title}
        </Text>
        {props.aside}
      </Row>
      {props.children}
    </Column>
  )
}

/** `Since 14:21`: the oldest thing on the list. The host writes the time. */
export const Since = (props: { at: number | null; word?: string }) => (
  <Row gap={4} align="center" visible={props.at !== null}>
    <Text role="small" tone="muted">
      {props.word ?? 'Since'}
    </Text>
    <Timestamp at={props.at} style="time" role="small" tone="muted" />
  </Row>
)

/** Before there is anything to show: reading, or why not. */
export const Waiting = () => (
  <Show when={loadError()} fallback={<Spinner testTag="loading" padding={32} />}>
    {(message: Accessor<string>) => (
      <EmptyState
        testTag="error"
        icon="monitor"
        title="Couldn’t read the computers"
        description={message()}
        actions={
          <Button testTag="retry" small enabled={iii.env.online} onPress={() => void load()}>
            Retry
          </Button>
        }
      />
    )}
  </Show>
)

// ── How a computer is ───────────────────────────────────────────────────────

export interface State {
  text: string
  tone: Tone
  /** Somebody is on it right now. */
  live: boolean
}

/** One line on a computer: who is on it, or since when nobody is. */
export function stateOf(s: Session): State {
  const last = lastAct(s)
  if (asks(s)) return { text: 'Waits for your answer', tone: 'attention', live: false }
  if (iHold(s)) return { text: 'You are in control', tone: 'default', live: true }
  if (holds(s)) return { text: 'Something else is in control', tone: 'default', live: true }
  if (works(s) && !last) return { text: `A task is on ${s.run?.app || 'it'}`, tone: 'muted', live: true }
  if (last && inUse(s)) return { text: `${did(last)} ${ago(last.at, now())}`, tone: 'muted', live: true }
  if (last) return { text: `Quiet for ${ago(last.at, now()).replace(' ago', '')}`, tone: 'muted', live: false }
  return { text: `Open for ${ago(s.openedAt, now()).replace(' ago', '')}`, tone: 'muted', live: false }
}

/** `An agent clicked`; `Clicked`, when nobody says who. */
const did = (act: Act): string => (act.conversation ? `An agent ${verb(act).toLowerCase()}` : verb(act))

export const StateLine = (props: { of: Session; testTag?: string; lines?: number }) => (
  <Row gap={8} align="center">
    <StatusDot tone="ok" visible={stateOf(props.of).live} />
    <Text role="small" tone={stateOf(props.of).tone} maxLines={props.lines ?? 1} weight={1} testTag={props.testTag}>
      {stateOf(props.of).text}
    </Text>
  </Row>
)

/** `The last 3 clicks changed nothing`, or null. */
export function stuckText(s: Session): string | null {
  const st = stuck(s)
  return st && `The last ${triedText(st)} changed nothing`
}

// ── Pictures of a screen ────────────────────────────────────────────────────

/** Amber where nothing came of it, blue elsewhere. */
export function pointOf(act: Act | null | undefined): PicturePoint | null {
  const spot = act ? spotOf(act, machineOf(act.computer)) : null
  return spot && act ? { ...spot, ...(wentNowhere(act) ? { tone: 'attention' } : { hue: 'blue' }) } : null
}

/**
 * Where the last press was, on the screen as `shown`: null once the screen took
 * another shape, for what was under that place is somewhere else since.
 */
export function pointOn(s: Session, shown = { width: s.width, height: s.height }): PicturePoint | null {
  const act = lastPlaced(s)
  const size = act && sizeOf(act, machineOf(act.computer))
  if (!size || !shown.width || !shown.height) return pointOf(act)
  const turned = (size.w * shown.height) / (size.h * shown.width)
  return Math.abs(turned - 1) < 0.02 ? pointOf(act) : null
}

/** The part of the screen an act was on. */
export function regionOf(act: Act | null | undefined, part = NEAR_IT): PictureRegion | null {
  const spot = act ? spotOf(act, machineOf(act.computer)) : null
  return spot && regionAround(spot.x, spot.y, part)
}

const shapeOf = (p: { width: number; height: number } | null | undefined): number =>
  p?.width && p.height ? p.width / p.height : 1.6

/** What an act touched, small: the part of the screen around it, or all of it when the place isn't known. */
export const Touched = (props: { act: Act; width: number; height: number; part?: number; onPress?: () => void }) => {
  // A page's own picture of an act whose pictures are gone: an empty box with the pointer's sign.
  const picture = () =>
    props.act.changed === false ? (props.act.after ?? props.act.before) : (props.act.before ?? props.act.after)
  return (
    <Show
      when={picture()}
      fallback={
        <Column width={props.width} height={props.height} align="center" justify="center">
          <Icon name="mouse-pointer-click" tone="faint" />
        </Column>
      }
    >
      {(p: Accessor<Picture>) => (
        <Image
          a11yLabel={`The screen of ${nameOf(props.act)} where it ${actTitle(props.act).toLowerCase()}`}
          file={fileOf(p(), keeps().pictureDays > 0)}
          width={props.width}
          height={props.height}
          fit="cover"
          radius={8}
          region={regionOf(props.act, props.part ?? 0.25)}
          point={pointOf(props.act)}
          {...(props.onPress ? { onPress: () => props.onPress?.() } : {})}
        />
      )}
    </Show>
  )
}

/** A computer's screen as it was a moment ago, small. A new node per computer: no other one's picture stands under its name. */
export const Thumb = (props: {
  of: Session
  picture: Picture | null
  width: number
  height?: number
  /** With the pointer where it was last pressed, when the picture is not from before that. */
  pointed?: boolean
}) => (
  <Show when={`${props.of.computer} ${props.picture ? 1 : 0}`} keyed>
    {(_: string) => (
      <Show
        when={props.picture}
        fallback={
          <Column
            width={props.width}
            height={props.height ?? props.width / 1.6}
            align="center"
            justify="center"
            testTag={`thumb-${props.of.session}`}
          >
            <Icon name={props.of.sees ? 'monitor' : 'eye-off'} tone="faint" />
          </Column>
        }
      >
        {(p: Accessor<Picture>) => (
          <Image
            testTag={`thumb-${props.of.session}`}
            a11yLabel={`The screen of ${nameOf(props.of)}`}
            file={fileOf(p(), false)}
            width={props.width}
            height={props.height ?? Math.round(props.width / shapeOf(p()))}
            fit="cover"
            radius={8}
            point={props.pointed && p().at >= (lastPlaced(props.of)?.at ?? Infinity) ? pointOn(props.of, p()) : null}
          />
        )}
      </Show>
    )}
  </Show>
)

export interface View {
  region: Accessor<PictureRegion | null>
  /** Less than the whole screen is in view. */
  near: Accessor<boolean>
  toggle: () => void
  /** The person moved it. */
  moved: (x: number, y: number, w: number, h: number) => void
  /** The pointer is at this place, and takes what is in view along before it leaves it. */
  along: (x: number, y: number) => void
}

/** This near the side of what is in view, in parts of that, the pointer takes it along. */
const SIDE_OF_VIEW = 0.18

/**
 * Which part of a screen is in view: near where it was last pressed, or all
 * of it. Only a button moves it, and with `follow` the next press there; one
 * the person moved stays where they put it.
 */
export function useView(
  of: Accessor<Session>,
  near: boolean,
  { follow = false, shape }: { follow?: boolean; shape?: () => number } = {},
): View {
  /** Half of the screen; in a box taller than the screen, as much of its height as fills the box. */
  const part = (): [w: number, h: number] => {
    const box = shape?.() ?? 0
    const screen = shapeOf(of())
    if (!box || box >= screen) return [NEAR_IT, NEAR_IT]
    const h = Math.min(0.85, (NEAR_IT * 1.25 * screen) / box)
    return [(h * box) / screen, h]
  }
  const place = () => {
    const spot = spotOf(lastPlaced(of()) ?? ({ x: null } as Act), machineOf(of().computer)) ?? { x: 0.5, y: 0.5 }
    return regionAround(spot.x, spot.y, ...part())
  }
  // Each set is a request, also of the region it had: the person may have moved the picture since.
  const [region, setRegion] = createSignal<PictureRegion | null>(null, { equals: false })
  const [close, setClose] = createSignal(near && untrack(() => !!regionOf(lastPlaced(of()))))
  let theirs = false
  /** What is in view, whoever moved it there. */
  let seen: PictureRegion | null = null
  const go = (to: boolean) => {
    theirs = false
    setClose(to)
    seen = to ? untrack(place) : null
    setRegion(seen)
  }
  if (untrack(close)) go(true)
  const pressed = createMemo(() => lastPlaced(of())?.id)
  createEffect(
    on(
      pressed,
      () => {
        if (follow && close() && !theirs) go(true)
      },
      { defer: true },
    ),
  )
  return {
    region,
    near: close,
    toggle: () => go(!close()),
    moved: (x, y, w, h) => {
      theirs = true
      seen = [x, y, w, h]
      setClose(w < 1 || h < 1)
    },
    along: (x, y) => {
      if (!untrack(close)) return
      const [left, top, w, h] = seen ?? untrack(place)
      const next = (from: number, size: number, at: number) => {
        const room = size * SIDE_OF_VIEW
        const to = Math.min(Math.max(from, at + room - size), at - room)
        return Math.min(Math.max(to, 0), Math.max(0, 1 - size))
      }
      const to: PictureRegion = [next(left, w, x), next(top, h, y), w, h]
      if (seen && to[0] === left && to[1] === top) return
      theirs = true
      seen = to
      setRegion(to)
    },
  }
}

/** In the place of a screen that can't be shown: why not. */
export const Blind = (props: { of: Session; height?: number; weight?: number }) => (
  <Column height={props.height} weight={props.weight} align="center" justify="center" gap={8} padding={24}>
    <Icon name="eye-off" tone="muted" />
    <Text tone="muted" align="center" testTag="blind">
      {props.of.blind ?? 'The screen of this computer can’t be shown.'}
    </Text>
  </Column>
)

/** The live screen, to look at: nothing a finger does on it reaches the computer. */
export const LiveScreen = (props: {
  of: Session
  height?: number
  weight?: number
  /** With one, the person can move and enlarge it. */
  view?: View
  testTag?: string
}) => (
  <Show when={props.of.sees} fallback={<Blind of={props.of} height={props.height} weight={props.weight} />}>
    {/* The column has the height: a computer's app gives a live screen none of its own. */}
    <Column height={props.height} weight={props.weight}>
      {/* Anew for another computer, also one opened with the number of one that is gone. */}
      <Show when={props.of.computer} keyed>
        <RemoteScreen
          testTag={props.testTag ?? 'live'}
          a11yLabel={`The screen of ${nameOf(props.of)}, live`}
          session={props.of.session}
          wire={WATCH}
          mode="view"
          mobile={false}
          width={-1}
          weight={1}
          zoom={!!props.view}
          region={props.view?.region() ?? null}
          point={pointOn(props.of)}
          placeholder="Waiting for its screen"
          onRegion={(x, y, w, h) => props.view?.moved(x, y, w, h)}
        />
      </Show>
    </Column>
  </Show>
)

/** As tall as the screen's shape asks for that width. */
export const tall = (s: Session, width: number): number => Math.round(width / shapeOf(s))

// ── What was done ───────────────────────────────────────────────────────────

/** `Clicked the same place 3 times`, `Clicked at the bottom right`. */
export function groupTitle(g: Group, here = false): string {
  const title = actTitle(g.act, machineOf(g.act.computer))
  if (g.count === 1) return title
  const spot = spotOf(g.act, machineOf(g.act.computer))
  return spot ? `${verb(g.act)} ${here ? 'here' : 'the same place'} ${g.count} times` : `${title}, ${g.count} times`
}

/** One thing that was done: when, what, and what came of it. */
export const ActRow = (props: {
  group: Group
  /** Names the computer: the list is of several. */
  named?: boolean
  selected?: boolean
  onPress?: () => void
  /** With the piece of the screen it touched. */
  pictured?: boolean
}) => {
  const act = () => props.group.act
  const said = () => (props.named ? outcomeOn(act(), nameOf(act())) : outcome(act()))
  return (
    <ListRow
      testTag={`act-${act().id}`}
      time={props.pictured ? null : act().at}
      hue={!props.pictured && wentNowhere(act()) ? 'amber' : 'none'}
      title={groupTitle(props.group, props.pictured)}
      subtitle={said()}
      selected={props.selected}
      onPress={() => props.onPress?.()}
      leading={props.pictured ? <Touched act={act()} width={72} height={46} /> : undefined}
      trailing={props.pictured ? <Timestamp at={act().at} style="time" role="codeSmall" tone="muted" /> : undefined}
    />
  )
}

/** A task that stopped at a field: when, and what it needs. */
export const AskedRow = (props: { of: Session; onPress: () => void }) => {
  const task = useTask(() => props.of)
  return (
    <ListRow
      testTag={`asked-${props.of.session}`}
      time={props.of.run?.endedAt ?? null}
      hue="amber"
      title="A task stopped to ask"
      subtitle={`${nameOf(props.of)}.${task()?.asks ? ` It needs “${task()?.asks}”` : ' It needs a text'}`}
      onPress={() => props.onPress()}
    />
  )
}

/** Where a list of what was done has nothing: nothing was, or nobody writes it down. */
export const Quiet = (props: { children: string }) => (
  <Text tone="muted" testTag="quiet" padding={[0, SIDE]}>
    {keeps().enabled ? props.children : 'What is done on them is not remembered here. Turn it on in What they did.'}
  </Text>
)

/** The three dots of a computer. */
export function More(props: { of: Session }) {
  let dots: NodeRef | undefined
  return (
    <IconButton
      ref={dots}
      testTag="more"
      icon="ellipsis-vertical"
      label={`More for ${nameOf(props.of)}`}
      onPress={() => void menu(props.of, dots ?? null)}
    />
  )
}

/** Something waits for the person: one line, and where to go. */
export const Notice = (props: { text: string; testTag: string; onPress: () => void }) => (
  <Card tone="attention" testTag={props.testTag} onPress={() => props.onPress()}>
    <Row gap={12} align="center">
      <Icon name="triangle-alert" tone="attention" />
      <Text role="strong" weight={1} testTag={`${props.testTag}-text`}>
        {props.text}
      </Text>
      <Icon name="chevron-right" tone="muted" size={16} />
    </Row>
  </Card>
)

/**
 * A piece per item, by its id: one that is read anew keeps its piece, with
 * what was written in it, and a press on it is not lost.
 */
export function Each<T>(props: {
  of: readonly T[]
  by: (one: T) => string
  children: (one: Accessor<T>, i: Accessor<number>) => JSX.Element
}) {
  const all = createMemo(() => new Map(props.of.map((one): [string, T] => [props.by(one), one])))
  const ids = createMemo(() => [...all().keys()], [], { equals: sameList })
  return (
    <For each={ids()}>
      {(id, i) =>
        props.children(
          // The last one stands while its piece leaves.
          createMemo<T>((last) => all().get(id) ?? last, untrack(all).get(id) as T),
          i,
        )
      }
    </For>
  )
}

/** Nobody goes for what appeared less than this before their tap. */
export const REACTION_MS = 400

/** What a press is for: what was there when the finger went for it, not what took its place as it came down. */
export function useAimed<T>(shown: Accessor<T>, by: (one: T) => string): Accessor<T> {
  let last = untrack(shown)
  let before = last
  let since = 0
  createEffect(() => {
    const next = shown()
    if (by(next) !== by(last)) {
      before = last
      since = Date.now()
    }
    last = next
  })
  // Where there was nothing, nobody went for anything else.
  return () => (before && Date.now() - since < REACTION_MS ? before : last)
}

/**
 * Whether a press is meant for the button that is there: not as it takes the
 * place of another one, for that is the second tap of a double one on the
 * other. `there` changes when what the button does changes.
 */
export function useMeant(there: Accessor<unknown> = () => 0): () => boolean {
  let since = Date.now()
  createEffect(
    on(
      there,
      () => {
        since = Date.now()
      },
      { defer: true },
    ),
  )
  return () => Date.now() - since >= REACTION_MS
}

/** Runs what a button asked for, once at a time. */
export function useBusy(): [Accessor<boolean>, (work: () => Promise<unknown>) => Promise<void>] {
  const [busy, setBusy] = createSignal(false)
  return [
    busy,
    async (work) => {
      if (busy()) return
      setBusy(true)
      try {
        await work()
      } finally {
        setBusy(false)
      }
    },
  ]
}
