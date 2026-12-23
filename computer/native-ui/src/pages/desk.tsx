/**
 * A wide window (D18): every open computer at the start, the one that is
 * looked at in the middle, live, with what was done on it under it; at the
 * end, who waits for the person and the whole list. Taking the wheel changes
 * the middle and nothing else.
 */
import {
  type Accessor,
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  For,
  iii,
  onCleanup,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  Timeline,
  type TimelineHighlight,
  Timestamp,
  untrack,
  useContext,
} from '@iii-dev/native-ui'
import { mayTake, push, stop } from '../actions'
import { controls } from '../device'
import {
  ChordRow,
  ControlsButton,
  Driven,
  fitting,
  KeyRow,
  moveWheel,
  NotYours,
  PadButton,
  TypeField,
  useWheel,
} from '../drive'
import { groups } from '../model/acts'
import type { Act, Session, Task } from '../model/api'
import { actions, asks, MINUTE, wentNowhere } from '../model/words'
import {
  actsOf,
  machineOf,
  more,
  nameOf,
  none,
  OnScreen,
  sessions,
  setChosen,
  stuck,
  usePicture,
  useTask,
  waiting,
  wall,
} from '../store'
import {
  ActRow,
  Blind,
  Each,
  groupTitle,
  isRoomy,
  isWide,
  More,
  Notice,
  Quiet,
  Section,
  SIDE,
  Since,
  StateLine,
  stateOf,
  stuckText,
  Thumb,
  Touched,
  useBusy,
  useMeant,
  useView,
  Waiting,
} from '../ui'
import { First } from './add'
import { Ask } from './task'
import { go, openText } from './wall'

/** The columns at the sides. */
const SCREENS = 235
const TOLD = 335
/** How many of the last things done are shown as pictures. */
const CROPS = 5
const GAP = 12
const NARROW = 620
/** The page's bar, the name over the screen, and what is under it. */
const AROUND = 330
/** The same while the keys are away. */
const BARE = 180
/** The buttons on a line of their own. */
const BUTTONS = 44

/** `open`: the computer to look at first; `drive`: with the wheel; `over`: taken from whoever has had it since then. */
export function DeskPage(props: { open?: string; drive?: boolean; over?: number }) {
  if (props.open) setChosen(props.open)
  const main = () => wall()[0]
  // The one in the middle stays there until it closes or the person picks another.
  createEffect(() => {
    const s = main()
    if (s) setChosen(s.session)
  })
  /** Which computer the person drives: never the next one, when this one closes or another is looked at. */
  const [driven, setDriven] = createSignal(props.drive ? (props.open ?? null) : null)
  const driving = () => driven() !== null && driven() === main()?.session
  const place = useContext(OnScreen)
  const own = props.drive
  // A foldable that closes: whoever drives here goes on at the page for a phone.
  onCleanup(() => {
    const id = untrack(driven)
    if (id && !own && untrack(place) && !untrack(isWide)) moveWheel(id)
  })
  const look = (s: Session) => {
    setDriven(null)
    setChosen(s.session)
  }
  return (
    <Page
      title="Computer"
      subtitle={sessions() ? openText() : undefined}
      actions={
        <>
          <Button testTag="day" kind="ghost" icon="history" onPress={() => go.did()}>
            The whole day
          </Button>
          <Button
            testTag="only-screen"
            kind="ghost"
            visible={!!main()?.sees}
            onPress={() => {
              const s = main()
              if (s) push('sideways', { session: s.session, watch: !driving() })
            }}
          >
            Only the screen
          </Button>
          <Button testTag="add" kind="outline" icon="plus" onPress={() => push('add')}>
            Open a computer
          </Button>
        </>
      }
    >
      <Show when={sessions()} fallback={<Waiting />}>
        <Show
          when={main()?.session}
          keyed
          fallback={
            <Row weight={1} justify="center">
              <Column width={560}>
                <First />
              </Column>
            </Row>
          }
        >
          {(_: string) => (
            <Row weight={1} align="stretch">
              <Screens onPick={look} />
              <Middle
                of={main()}
                driving={driving()}
                over={props.over}
                onDrive={(on) => setDriven(on ? main().session : null)}
                onPick={look}
              />
              <Show when={isRoomy()}>
                <Scroll width={TOLD}>
                  <ToldOn of={main()} onPick={look} />
                </Scroll>
              </Show>
            </Row>
          )}
        </Show>
      </Show>
    </Page>
  )
}

/** Every computer that is open. A press looks at it; the one that waits is told apart by its words. */
function Screens(props: { onPick: (s: Session) => void }) {
  return (
    <Scroll width={SCREENS} testTag="screens">
      <Column gap={8} padding={GAP}>
        <Each of={[...(sessions() ?? [])].sort((a, b) => b.openedAt - a.openedAt)} by={(s) => s.session}>
          {(s) => <Screen of={s()} onPress={() => props.onPick(s())} />}
        </Each>
      </Column>
    </Scroll>
  )
}

function Screen(props: { of: Session; onPress: () => void }) {
  const picture = usePicture(() => props.of, MINUTE)
  return (
    <Card
      testTag={`screen-${props.of.session}`}
      selected={wall()[0]?.session === props.of.session}
      onPress={() => props.onPress()}
      padding={8}
      gap={8}
    >
      <Thumb of={props.of} picture={picture()} width={SCREENS - 2 * GAP - 18} />
      <Column gap={2} padding={[0, 4, 4, 4]}>
        <Text role="strong" maxLines={1}>
          {nameOf(props.of)}
        </Text>
        <Show when={stuck(props.of) && wall()[0]?.session !== props.of.session} fallback={<StateLine of={props.of} />}>
          <Text role="small" tone="attention">
            {stuckText(props.of) ?? ''}
          </Text>
        </Show>
      </Column>
    </Card>
  )
}

function Middle(props: {
  of: Session
  driving: boolean
  over?: number
  onDrive: (on: boolean) => void
  onPick: (s: Session) => void
}) {
  const wheel = useWheel(
    () => props.of,
    () => props.driving,
    props.over,
  )
  const view = useView(() => props.of, false)
  const [busy, once] = useBusy()
  const [stopping, stopIt] = useBusy()
  // Taking the wheel and giving it back are at one place, for whichever computer is in the middle.
  const meant = useMeant(createMemo(() => `${props.driving} ${props.of.session}`))
  /** The width the screen has; its height follows its shape, and leaves room for what is under it. */
  const width = () => Math.max(320, iii.env.width - SCREENS - (isRoomy() ? TOLD : 0) - 2 * 24)
  /** No room for a name, or for a line of keys, beside the buttons: on half of a foldable. */
  const narrow = () => width() < NARROW
  const height = () => {
    const { width: w, height: h } = props.of
    const whole = width() / (w && h ? w / h : 1.6)
    const around = (props.driving && !controls() ? BARE : AROUND) + (narrow() ? BUTTONS : 0)
    const room = Math.max(260, iii.env.height - around)
    // It takes the shape of the room there is, and not the room its shape needs.
    return Math.round(props.driving && fitting(props.of) ? room : Math.min(whole, room))
  }
  const said = () => {
    if (!props.driving) return stuckText(props.of) ?? stateOf(props.of).text
    if (wheel.mine()) return `You are in control, ${wheel.said()}`
    return wheel.lost() ? 'Only watching' : 'Taking control'
  }
  const name = () => (
    <Column weight={narrow() ? undefined : 1} gap={2}>
      <Text role="heading" maxLines={1} testTag="main-name">
        {nameOf(props.of)}
      </Text>
      <Text
        role="small"
        tone={!props.driving && stuck(props.of) ? 'attention' : 'muted'}
        maxLines={narrow() ? 2 : 1}
        testTag="main-state"
      >
        {said()}
      </Text>
    </Column>
  )
  const buttons = () => (
    <>
      <Button testTag="near" kind="ghost" visible={props.of.sees} onPress={() => view.toggle()}>
        {view.near() ? 'Whole screen' : 'Larger'}
      </Button>
      <Show
        when={!props.driving}
        fallback={
          <>
            <PadButton />
            <ControlsButton />
            <Button
              testTag="give-back"
              kind="primary"
              loading={busy()}
              onPress={() =>
                meant() &&
                void once(async () => {
                  await wheel.back()
                  props.onDrive(false)
                })
              }
            >
              {wheel.end()}
            </Button>
          </>
        }
      >
        <Button testTag="stop" kind="outline" loading={stopping()} onPress={() => void stopIt(() => stop(props.of))}>
          Stop
        </Button>
        <Button
          testTag="wheel"
          kind="primary"
          icon="hand"
          visible={props.of.sees}
          onPress={() =>
            meant() &&
            void mayTake(props.of).then((may) => {
              if (!may) return
              wheel.take()
              props.onDrive(true)
            })
          }
        >
          Take control
        </Button>
      </Show>
      <More of={props.of} />
    </>
  )
  return (
    <Column weight={1} padding={[GAP, 24, 0, 24]} gap={GAP}>
      <Show
        when={narrow()}
        fallback={
          <Row gap={8} align="center">
            {name()}
            {buttons()}
          </Row>
        }
      >
        <Column gap={8}>
          {name()}
          <Row gap={8} align="center" justify="end">
            {buttons()}
          </Row>
        </Column>
      </Show>
      <Show when={props.of.sees} fallback={<Blind of={props.of} height={200} />}>
        <Driven of={props.of} mine={props.driving && wheel.mine()} view={view} height={height()} />
      </Show>
      <Scroll weight={1}>
        <Column gap={GAP} padding={[0, 0, 24, 0]}>
          <NotYours of={props.of} wheel={wheel} />
          <Show when={props.driving && controls()}>
            <Column gap={8}>
              <Show
                when={!narrow()}
                fallback={
                  <>
                    <KeyRow of={props.of} enabled={wheel.mine()} width={width()} />
                    <ChordRow of={props.of} enabled={wheel.mine()} />
                  </>
                }
              >
                <Row gap={GAP}>
                  <Column width={360}>
                    <KeyRow of={props.of} enabled={wheel.mine()} width={360} />
                  </Column>
                  <Column weight={1}>
                    <ChordRow of={props.of} enabled={wheel.mine()} />
                  </Column>
                </Row>
              </Show>
              <TypeField of={props.of} enabled={wheel.mine()} told />
            </Column>
          </Show>
          <Lately of={props.of} width={width()} pictured={!props.driving} />
          <Show when={!isRoomy()}>
            <ToldOn of={props.of} onPick={props.onPick} />
          </Show>
        </Column>
      </Scroll>
    </Column>
  )
}

/** The part of the day in which something was done here: a mark each, and where nothing came of them. */
function Lately(props: { of: Session; width: number; pictured: boolean }) {
  const mine = createMemo(() => actsOf(props.of.computer))
  /** The last piece of work: what is before a long pause is on the page of the day. */
  const recent = createMemo(() => {
    const all = mine()
    const end = all.findIndex((a, i) => i > 0 && all[i - 1].at - a.at > 20 * MINUTE)
    return end < 0 ? all : all.slice(0, end)
  })
  const span = () => {
    const last = recent()[0]?.at ?? 0
    const first = Math.min(recent()[recent().length - 1]?.at ?? 0, last - 5 * MINUTE)
    const room = (last - first) * 0.04
    return { from: first - room, to: last + room }
  }
  const nowhere = (): TimelineHighlight[] => {
    const st = stuck(props.of)
    if (!st) return []
    const from = recent()[st.count - 1]?.at ?? st.act.at
    return [{ at: from, for: Math.max(1, st.act.at - from), tone: 'attention', label: 'Nothing changed' }]
  }
  const crops = createMemo(() => groups(recent(), machineOf).slice(0, CROPS).reverse())
  const width = () => Math.floor((props.width - (CROPS - 1) * GAP) / CROPS)
  const open = (act: Act) => go.did({ computer: act.computer, act: act.id })
  return (
    <Show when={recent().length}>
      <Column gap={GAP}>
        <Timeline
          testTag="lately"
          a11yLabel={`${actions(recent().length, false)} on ${nameOf(props.of)}`}
          width={-1}
          labelWidth={0}
          from={span().from}
          to={span().to}
          tracks={[
            {
              id: props.of.computer,
              label: nameOf(props.of),
              marks: recent()
                .slice(0, 60)
                .map((a) => ({ at: a.at, id: a.id, state: a.ok ? 'ok' : 'failed' })),
            },
          ]}
          highlights={nowhere()}
          onSelect={(_id: string, mark: string | null) => {
            const act = recent().find((a) => a.id === mark) ?? recent()[0]
            if (act) open(act)
          }}
        />
        <Show when={props.pictured}>
          <Row gap={GAP} align="start" testTag="crops">
            <For each={crops()}>
              {(g) => (
                <Column width={width()} gap={4}>
                  <Touched
                    act={g.act}
                    width={width()}
                    height={Math.round(width() * 0.62)}
                    onPress={() => open(g.act)}
                  />
                  <Timestamp at={g.act.at} style="time" role="codeSmall" tone="muted" />
                  <Text role="small" maxLines={2} tone={wentNowhere(g.act) ? 'attention' : 'default'}>
                    {groupTitle(g, true)}
                  </Text>
                </Column>
              )}
            </For>
          </Row>
        </Show>
      </Column>
    </Show>
  )
}

/** Who waits for the person, and everything done on this one. */
function ToldOn(props: { of: Session; onPick: (s: Session) => void }) {
  const mine = createMemo(() => actsOf(props.of.computer))
  const others = () => waiting().filter((s) => s.session !== props.of.session && !asks(s))
  return (
    <Column gap={16} padding={[GAP, 0, 24, 0]}>
      <Column gap={8} padding={[0, SIDE]}>
        <Each of={waiting().filter(asks)} by={(s) => s.session}>
          {(s) => <Asks of={s()} />}
        </Each>
        <Each of={others()} by={(s) => s.session}>
          {(s) => (
            <Notice
              testTag={`stuck-${s().session}`}
              text={`${stuckText(s())} on ${nameOf(s())}`}
              onPress={() => props.onPick(s())}
            />
          )}
        </Each>
      </Column>
      <Section
        testTag="acts"
        title={`ON ${nameOf(props.of).toUpperCase()}`}
        aside={<Since at={mine()[mine().length - 1]?.at ?? null} />}
      >
        <Show when={mine().length} fallback={<Quiet>{none()}</Quiet>}>
          <Column>
            <For each={mine().slice(0, 40)}>
              {(act) => (
                <ActRow group={{ act, count: 1 }} onPress={() => go.did({ computer: act.computer, act: act.id })} />
              )}
            </For>
          </Column>
          <Show
            when={!more()}
            fallback={
              <Row padding={[0, SIDE]}>
                <Button testTag="older" kind="ghost" small onPress={() => go.did({ computer: props.of.computer })}>
                  All of it
                </Button>
              </Row>
            }
          >
            <Row gap={4} padding={[4, SIDE]}>
              <Text role="small" tone="muted">
                Nothing on the list before
              </Text>
              <Timestamp at={mine()[mine().length - 1]?.at ?? null} style="time" role="small" tone="muted" />
            </Row>
          </Show>
        </Show>
      </Section>
    </Column>
  )
}

/** The question of a task that waits, read once for its computer. */
function Asks(props: { of: Session }) {
  const task = useTask(() => props.of)
  return <Show when={task()}>{(t: Accessor<Task>) => <Ask of={props.of} task={t()} />}</Show>
}
