/** What can be done now, by stage: under the surface on a phone, beside it in a wide window. */

import {
  type Accessor,
  Box,
  Button,
  Card,
  Column,
  createMemo,
  Divider,
  IconButton,
  iii,
  type JSX,
  Match,
  on,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { bringBackWithUndo } from './actions'
import type { Desk } from './desk'
import {
  askIn,
  grows,
  isLying,
  largest,
  letters,
  linesIn,
  linesTall,
  noSide,
  overKeys,
  overWidth,
  phoneRoom,
  placeOf,
  pointing,
  roomyIcon,
  say,
  sideRoom,
  type Tall,
  takes,
} from './fit'
import type { Note, OpenRound, Round } from './model/api'
import { questionsOf } from './model/asked'
import { buttonWidth, wordsWidth } from './model/letters'
import { momentText } from './model/time'
import { aboutOf, count, roundTitle, roundWithTitle, sendWords } from './model/words'
import {
  Asked,
  askedTall,
  Drafts,
  fieldTall,
  type Low,
  NoteLine,
  NoteLines,
  notesTall,
  noteTall,
  PIN,
  Question,
  questionTall,
  stuckLine,
  UnderWay,
  unfinished,
  Waits,
  WriteNote,
  wayTall,
} from './notes'
import { clock, now, putAway, toast } from './store'
import { isTight, isWide, Told, Under, Upto } from './ui'

const wayTitle = (desk: Desk, open: OpenRound): string => roundWithTitle(desk.drawing()?.head.agent ?? null, open)
const wayHead = (desk: Desk, open: OpenRound): string =>
  open.round.status === 'drawing' ? `Drawing round ${open.round.round}` : wayTitle(desk, open)
const wayCount = (open: OpenRound): string => {
  const { round, notes } = open
  if (notes.length) return `${notes.filter((n) => n.state === 'done').length} of ${notes.length}`
  return round.steps.length ? `${round.steps.filter((s) => s.state === 'done').length} of ${round.steps.length}` : ''
}

/** `1 of 3 notes are done.` Nothing before the first one is. */
const wayLine = (open: OpenRound): string => {
  const said = wayCount(open)
  return said && !said.startsWith('0 ') ? `${said} ${open.notes.length ? 'notes' : 'screens'} are done.` : ''
}

/** `Round 4, done 14:31`. */
const doneLine = (round: Round): string =>
  round.doneAt ? `${round.title}, ${momentText(clock(), round.doneAt, now()).replace('Today, ', 'done ')}` : round.title

const HOLD = 'Hold to see it before'
const GOOD = 'Looks good'

/**
 * Pressed, the surface shows the screens as they were; let go, as they are. Nothing was there before the first drawing:
 * that one is seen again. Where its words don't fit they are fewer, and say all the same that it is held.
 */
function HoldButton(props: { desk: Desk; round: Round; beside?: boolean }) {
  const { desk } = props
  /** While it is held, which round one sees. */
  const word = () => {
    // Other words would make it another width, and the button beside it would jump.
    if (props.beside) return HOLD
    if (!desk.held()) return say(sideRoom(), [HOLD, 'Hold: before'])
    const before = desk.roundOf(props.round.round - 1)
    if (!before) return say(sideRoom(), ['As it was before', 'As it was'])
    return say(sideRoom(), [`As after ${before.title}`, `As after round ${before.round}`, `Round ${before.round}`])
  }
  const side = () => (props.beside ? undefined : 'stretch')
  return (
    <Show
      when={!desk.canWatch()}
      fallback={
        <Button
          testTag="watch-here"
          icon={roomyIcon('rotate-ccw')}
          a11yLabel="Watch it again"
          alignSelf="stretch"
          enabled={!desk.watching()}
          onPress={desk.watch}
        >
          {say(sideRoom(), ['Watch it again', 'Watch again'], { icon: !!roomyIcon('rotate-ccw') })}
        </Button>
      }
    >
      <Button
        testTag="hold"
        alignSelf={side()}
        a11yLabel={HOLD}
        enabled={desk.round.value() !== null}
        onPress={() => toast('Hold it to see the screens as they were', 'info')}
        onHold={(phase) => desk.hold(phase === 'start' || phase === 'back')}
      >
        {word()}
      </Button>
    </Show>
  )
}

const undo = (desk: Desk, round: number): void => {
  const title = desk.roundOf(round)?.title ?? (round === 0 ? 'The start' : `Round ${round}`)
  void bringBackWithUndo(desk.id, {
    round,
    now: desk.last(),
    said: (made) => `${title} is back, as round ${made.round}. Nothing was lost`,
  }).then(() => desk.seePast(null))
}

// ── Beside the surface ──────────────────────────────────────────────────────

const PAD = 20

function Head(props: { title: string; line: string }) {
  return (
    <Column gap={4} padding={[0, 0, 8, 0]}>
      <Text testTag="panel-title" role="title" size={20} maxLines={3}>
        {props.title}
      </Text>
      <Text testTag="panel-line" role="small" tone="muted">
        {props.line}
      </Text>
    </Column>
  )
}

/** What an agent asks beside a canvas has the lines it needs, up to these. */
const SIDE_LINES = 8

export function SidePanel(props: { desk: Desk; agent: JSX.Element }) {
  const { desk } = props
  const typing = () => grows() && desk.writing() !== null
  /** Once for each note: a field that goes somewhere else in the middle of a word is another one. */
  const low = createMemo(
    on(
      () => desk.writing()?.begun,
      () => typing() && hasRoomLow(),
    ),
  )
  return (
    <>
      <Scroll testTag="side" weight={1}>
        <Column gap={6} padding={[20, PAD]}>
          <Choose>
            <Match when={desk.stage() === 'past'}>
              <PastPanel desk={desk} />
            </Match>
            <Match when={desk.stage() === 'sent' && desk.underWay()}>
              {(open: Accessor<OpenRound>) => (
                <>
                  <Head
                    title={wayHead(desk, open())}
                    line={[wayLine(open()), 'You can close this: the work goes on.'].filter(Boolean).join(' ')}
                  />
                  <UnderWay desk={desk} open={open()} room={sideRoom()} />
                  <NextNotes desk={desk} />
                </>
              )}
            </Match>
            <Match when={desk.stage() === 'done'}>
              <DonePanel desk={desk} />
            </Match>
            <Match when={desk.stage() === 'draft'}>
              <Head
                title={
                  desk.drafts().length || desk.writing() ? `Notes for round ${desk.next()}` : 'What should change?'
                }
                line={
                  desk.drafts().length || desk.writing()
                    ? 'They go together, and the agent answers each one.'
                    : 'Pick a spot on any screen and say it in your words. Add as many as you like.'
                }
              />
              <Question
                notes={desk.questions()}
                round={desk.asking()}
                room={sideRoom()}
                lines={SIDE_LINES}
                onOpen={desk.seeAnswers}
                onReply={desk.reply}
              />
              <Show when={desk.questions().length && desk.drafts().length}>
                <Divider />
              </Show>
              <Drafts of={desk} />
            </Match>
          </Choose>
          <Show when={desk.stage() !== 'past'}>
            {/* One for all the stages: what is typed goes on when the notes are sent, or a round is done. */}
            <Show when={!typing()}>
              <AddNote desk={desk} />
            </Show>
            <Waits of={desk} boards={desk.boards()} />
          </Show>
        </Column>
      </Scroll>
      <Show
        when={typing()}
        fallback={
          <>
            <Divider />
            <Column testTag="side-end" padding={[6, 0, PAD, 0]} gap={6}>
              {props.agent}
              <Column gap={8} padding={[0, PAD]}>
                <GoodButton desk={desk} stretch />
                <SendButton desk={desk} room={sideRoom()} stretch />
              </Column>
            </Column>
          </>
        }
      >
        <Show
          when={low()}
          fallback={
            <>
              <Divider />
              <Column padding={[6, MARGIN, 8, MARGIN]}>
                <WriteNote desk={desk} line />
              </Column>
            </>
          }
        >
          <WriteLow desk={desk} />
        </Show>
      </Show>
    </>
  )
}

/** Around what stands over the surface. */
const MARGIN = 12
/** From all that one writes with to the least of it. The beginnings go before what one can't do without. */
const LOW: readonly Low[] = [
  { lines: 3, begins: true },
  { lines: 2, begins: true },
  { lines: 2, begins: false },
]
/** The field gives way before what is asked and the buttons do: a host leaves it a line, and the rest scrolls in it. */
const LEAST: Low = { lines: 1, begins: false }
const lowTall =
  (low: Low): Tall =>
  (times) =>
    1 + 10 + 8 + fieldTall(low, isTight())(times) + 14 + (noSide() ? 2 * MARGIN : 0)
/**
 * Whether the buttons have their place at the end of all that one writes with, over the keyboard, with a line of what is
 * asked and one of the field, however large the letters are. More than that only says what else is there. In a lower
 * window the buttons are beside the field, which says what is asked.
 */
const hasRoomLow = (): boolean => overKeys(lowTall(LEAST), letters()) >= 20 * letters()

/**
 * What one writes with on a touch screen, beside a canvas: over the keyboard, in the place of the agent and of what
 * sends the notes. Whatever else there is scrolls above it.
 */
function WriteLow(props: { desk: Desk; over?: boolean }) {
  const { desk } = props
  const asked = createMemo(() => askedTall(desk, sideRoom()))
  const low = createMemo(() => LOW.find((one) => overKeys(lowTall(one)) >= asked()(largest())) ?? LOW[LOW.length - 1])
  const place = createMemo(() => {
    const [all, rest] = [asked(), lowTall(low())]
    return overKeys(rest) >= Math.min(all(largest()), 2 * 20 * largest())
      ? placeOf(all, rest, { typing: true, alone: true })
      : // Two lines of it, where the field can give that much.
        placeOf(all, lowTall(LEAST), { typing: true, alone: true, cap: 2 * 20 * letters(), times: letters() })
  })
  return (
    <>
      <Divider visible={!noSide()} />
      <Column testTag="writing-low">
        <Upto
          testTag="low-asked"
          height={place().height}
          of={desk.asked() ?? undefined}
          padding={[10, PAD, 0, PAD]}
          over={props.over ? overWidth() : undefined}
        >
          <Asked desk={desk} />
        </Upto>
        <WriteNote desk={desk} low={low()} pad={[8, PAD, 14, PAD]} over={props.over ? overWidth() : undefined} />
      </Column>
    </>
  )
}

/** What the zoom has at the end of the surface, with what is around it. */
const ZOOM = 200

/**
 * With the panel put away, over the surface: what waits for the person, where to point, and what one writes with. On a
 * phone it is the only way back to the panel: with nothing to say it has the panel's title.
 */
export function Over(props: { desk: Desk }) {
  const { desk } = props
  const room = () =>
    (iii.env.width || 390) -
    (isWide() ? ZOOM : 2 * MARGIN) -
    2 * MARGIN -
    (desk.aiming() ? 8 + takes('Stop', { small: true }) : 0)
  const said = createMemo(() => {
    const [stage, way, r] = [desk.stage(), desk.underWay(), desk.round.value()?.round]
    const isAiming = desk.aiming()
    // While one points, that is what the line is for.
    const asked = isAiming ? [] : stage === 'draft' ? desk.questions() : questionsOf(desk.notes(), desk.drafts())
    const isStuck = stage === 'sent' && !!way && (way.round.stuck || !desk.drawing()?.head.agent)
    const point = `${pointing()} the spot`
    const all = [
      asked.length ? askIn(asked[0].question ?? '', room(), 1, 12) : '',
      isStuck && way ? stuckLine(desk, way) : '',
      desk.drafts().length ? unsent(desk) : desk.aside().length ? unfinished(desk.boards(), desk.aside()[0]) : '',
      isAiming ? point : '',
      stage === 'past' ? pastTitle(desk) : '',
      stage === 'sent' && way && !isStuck ? wayHead(desk, way) : '',
      stage === 'done' && r ? roundTitle(r) : '',
    ].filter(Boolean)
    if (!all.length && !isWide()) all.push(desk.picked()?.name ?? 'All screens')
    const some = isAiming
      ? [[...all.slice(0, -1), `${point} that should change`], all, [point]]
      : [all, all.slice(0, 1)]
    return {
      words: say(
        room() + 20,
        some.map((one) => one.join(' · ')),
        { small: true },
      ),
      asks: isStuck || asked.length > 0,
    }
  })
  return (
    <Show when={desk.over()} fallback={<Show when={said().words && !(isWide() && desk.quiet())}>{told()}</Show>}>
      <WriteOver desk={desk} />
    </Show>
  )
  function told() {
    return (
      <Column align="start" padding={MARGIN}>
        <Told words={said().words} room={room()} asks={said().asks}>
          <Button testTag="stop" small visible={desk.aiming()} onPress={desk.stopNoting}>
            Stop
          </Button>
        </Told>
      </Column>
    )
  }
}

/** As wide as the panel, and all that is said in it fits here as it does there. */
function WriteOver(props: { desk: Desk }) {
  const { desk } = props
  const low = createMemo(on(() => desk.writing()?.begun, hasRoomLow))
  /** On a phone that lies down, and in a window that is as low: the buttons are beside the field. */
  const isLine = () => isLying() || (grows() && !low())
  const isTall = () => low() || isLine()
  return (
    <Column
      testTag="over"
      width={overWidth() + 2 * MARGIN}
      height={isTall() ? undefined : -1}
      padding={isLying() ? [0, MARGIN, 6, MARGIN] : MARGIN}
    >
      <Card padding={[1, 0]} gap={0} height={isTall() ? undefined : -1}>
        <Show
          when={!isLine()}
          fallback={
            <Upto height={undefined} padding={[5, 6, 5, 6]} over={overWidth()}>
              <WriteNote desk={desk} line />
            </Upto>
          }
        >
          <Show
            when={low()}
            fallback={
              <Scroll weight={1}>
                <Column padding={[14, PAD]}>
                  <WriteNote desk={desk} />
                </Column>
              </Scroll>
            }
          >
            <WriteLow desk={desk} over />
          </Show>
        </Show>
      </Card>
    </Column>
  )
}

/** Where a new note begins: nothing, where to point, or the words. */
function AddNote(props: { desk: Desk }) {
  const { desk } = props
  const above = () => (desk.stage() === 'draft' || desk.drafts().length ? 8 : 16)
  return (
    <Column padding={[above(), 0, 0, 0]}>
      <Show when={!desk.writing()} fallback={<WriteNote desk={desk} />}>
        <Show
          when={desk.aiming()}
          fallback={
            <Button
              testTag="add-note"
              icon={roomyIcon('plus')}
              alignSelf="stretch"
              enabled={desk.boards().length > 0}
              onPress={desk.startNote}
            >
              Add a note
            </Button>
          }
        >
          <Aim desk={desk} />
        </Show>
      </Show>
    </Column>
  )
}

function Aim(props: { desk: Desk }) {
  const { desk } = props
  return (
    <Column gap={10} testTag="aiming">
      <Text role="strong">{`${pointing()} the spot that should change`}</Text>
      <Row gap={8}>
        <Button
          testTag="whole"
          small
          weight={1}
          a11yLabel="About all of it"
          onPress={() => desk.write({ board: null, x: null, y: null })}
        >
          {say(sideRoom() - 8 - takes('Stop', { small: true }), ['About all of it', 'All of it'], { small: true })}
        </Button>
        <Button testTag="stop" small onPress={desk.stopNoting}>
          Stop
        </Button>
      </Row>
    </Column>
  )
}

/** Notes written while a round is being drawn: they are the next one. */
function NextNotes(props: { desk: Desk }) {
  const { desk } = props
  return (
    <Show when={desk.drafts().length}>
      <Column padding={[14, 0, 0, 0]}>
        <Text role="strong" padding={[0, 0, 4, 0]}>
          For the round after this one
        </Text>
        <Drafts of={desk} />
      </Column>
    </Show>
  )
}

function SendButton(props: { desk: Desk; room: number; stretch?: boolean }) {
  const { desk } = props
  const n = () => desk.drafts().length
  const icon = () => (props.stretch ? roomyIcon('arrow-up') : 'arrow-up')
  return (
    <Button
      testTag="send"
      kind="primary"
      icon={icon()}
      alignSelf={props.stretch ? 'stretch' : undefined}
      a11yLabel={`Send ${count(n(), 'note')}`}
      visible={n() > 0 && desk.stage() !== 'past'}
      enabled={iii.env.online}
      loading={desk.sending()}
      onPress={() => void desk.sendAll()}
    >
      {say(props.room, sendWords(n()), { icon: !!icon() || desk.sending() })}
    </Button>
  )
}

/** Puts the answers away. Beside the button that sends notes, that one comes first. */
const GoodButton = (props: { desk: Desk; stretch?: boolean }) => (
  <Button
    testTag="good"
    kind={props.stretch && props.desk.drafts().length ? undefined : 'primary'}
    alignSelf={props.stretch ? 'stretch' : undefined}
    visible={props.desk.stage() === 'done'}
    onPress={props.desk.looksGood}
  >
    {GOOD}
  </Button>
)

const unsent = (desk: Desk) => `${count(desk.drafts().length, 'note')}, not sent`

/** The notes that wait while the answers have their place, and the way to them. */
const UnsentLine = (props: { desk: Desk }) => (
  <Row gap={8} testTag="unsent">
    <Text testTag="unsent-words" role="strong" weight={1} padding={[8, 0]} onPress={props.desk.startNote}>
      {unsent(props.desk)}
    </Text>
    <IconButton
      testTag="see-unsent"
      icon="chevron-right"
      label={props.desk.drafts().length === 1 ? 'See it' : 'See them'}
      onPress={props.desk.startNote}
    />
  </Row>
)

function DonePanel(props: { desk: Desk }) {
  const { desk } = props
  const round = () => desk.round.value()?.round ?? desk.roundOf(desk.answered())
  const earlier = () => (desk.news()?.rounds ?? 1) - 1
  return (
    <Show when={round()} fallback={<Spinner />}>
      {(r: Accessor<Round>) => (
        <>
          <Head title={roundTitle(r())} line={`${doneLine(r())}.`} />
          {/* Over the answers, however many these are. */}
          <Show when={desk.drafts().length}>
            <UnsentLine desk={desk} />
            <Divider />
          </Show>
          <Show when={aboutOf(r())}>
            <Text tone="muted">{aboutOf(r()) ?? ''}</Text>
          </Show>
          <Show when={r().summary}>
            <Text testTag="summary">{r().summary ?? ''}</Text>
          </Show>
          <Show when={desk.round.error()}>
            <Text tone="danger">{desk.round.error()}</Text>
          </Show>
          <NoteLines notes={desk.notes()}>
            {(note) => (
              <NoteLine
                note={note()}
                under="none"
                onPress={() => desk.showNote(desk.notes().findIndex((n) => n.id === note().id))}
                onReply={() => desk.reply(note())}
              />
            )}
          </NoteLines>
          <Column gap={8} padding={[8, 0, 0, 0]}>
            <HoldButton desk={desk} round={r()} />
            <Button
              testTag="compare"
              icon={roomyIcon('columns-2')}
              alignSelf="stretch"
              visible={r().changes > 0 && !desk.canWatch()}
              onPress={() => desk.openRound(r().round, desk.current()?.board ?? undefined)}
            >
              Side by side
            </Button>
            <Button
              testTag="earlier"
              kind="ghost"
              visible={earlier() > 0}
              alignSelf="stretch"
              a11yLabel={`See the ${count(earlier(), 'round')} before it`}
              onPress={desk.openRounds}
            >
              {say(sideRoom(), [`See the ${count(earlier(), 'round')} before it`, 'Earlier rounds'])}
            </Button>
          </Column>
        </>
      )}
    </Show>
  )
}

const pastTitle = (desk: Desk) => `As it was after round ${desk.past() ?? 0}`

function PastPanel(props: { desk: Desk }) {
  const { desk } = props
  const n = () => desk.past() ?? 0
  const round = createMemo(() => desk.roundOf(n()))
  return (
    <>
      <Head
        title={pastTitle(desk)}
        line={[round()?.title, round()?.doneAt ? momentText(clock(), round()?.doneAt ?? 0, now()) : '']
          .filter(Boolean)
          .join(' · ')}
      />
      <Show when={aboutOf(round())}>
        <Text tone="muted">{aboutOf(round()) ?? ''}</Text>
      </Show>
      <Show when={desk.pastError()}>
        <Text testTag="past-error" tone="danger">
          {desk.pastError()}
        </Text>
      </Show>
      <Column gap={8} padding={[10, 0, 0, 0]}>
        <Button testTag="now" kind="primary" alignSelf="stretch" onPress={() => desk.seePast(null)}>
          Back to now
        </Button>
        <Button
          testTag="bring-back"
          icon={roomyIcon('rotate-ccw')}
          alignSelf="stretch"
          enabled={desk.pastReady() && !desk.underWay()}
          onPress={() => undo(desk, n())}
        >
          Bring it back
        </Button>
        <Button
          testTag="what-changed"
          icon={roomyIcon('columns-2')}
          alignSelf="stretch"
          a11yLabel="What it changed"
          onPress={() => desk.openRound(n())}
        >
          {say(sideRoom(), ['What it changed', 'Its changes'], { icon: !!roomyIcon('columns-2') })}
        </Button>
      </Column>
      <Show when={desk.underWay()}>
        <Text role="small" tone="muted">
          It can come back once the round being drawn is done.
        </Text>
      </Show>
    </>
  )
}

// ── Under the surface ───────────────────────────────────────────────────────

/** Lines an agent's question has under a canvas: the rest is a tap away. */
const PHONE_LINES = 3
/** Notes shown before they scroll. */
const MOST_LINES = 3
const LINES = 208

/** Android has no gap in a Row whose children are at both ends: the first of them brings it. */
const APART = 10

/**
 * Two buttons side by side, and one under the other when the letters are large. Neither has a weight: in a Row that
 * wraps, each phone makes something else of it.
 */
const Pair = (props: { first: JSX.Element; children: JSX.Element }) => (
  <Row gap={10} wrap justify="spaceBetween">
    <Box padding={[0, APART, 0, 0]}>{props.first}</Box>
    {props.children}
  </Row>
)

/** What each of these takes under the screens, at the most: their words, what never grows, and the margins. */
const MARGINS = 12 + 10 + 10 + 16 + 1
/** The button at the end of a title. */
const CLOSE = 44
/**
 * The title of the panel, in two lines at the most, and what puts the panel away at the end of the first. It is of a
 * size that leaves most of them one line with the largest letters. A word beside it goes under it when there is no room
 * for both.
 */
function PhoneHead(props: { desk: Desk; title: string; beside: string; bad?: boolean; onBeside?: () => void }) {
  return (
    <Row align="start">
      <Column weight={1} padding={[10, 0, 8, 0]}>
        <Row gap={10} align="end" justify="spaceBetween" wrap>
          <Text testTag="panel-title" role="heading" maxLines={2} padding={[0, APART, 0, 0]}>
            {props.title}
          </Text>
          <Text
            testTag={props.onBeside ? 'which-round' : 'panel-line'}
            role="small"
            tone={props.bad ? 'danger' : 'muted'}
            maxLines={2}
            visible={!!props.beside}
            onPress={props.onBeside}
          >
            {props.beside}
          </Text>
        </Row>
      </Column>
      <IconButton
        testTag="close-panel"
        icon="chevron-down"
        label="Close this panel"
        size={CLOSE}
        visible={props.desk.surface().length > 0}
        onPress={() => putAway(true)}
      />
    </Row>
  )
}
/** How tall that is, less what is around it. */
const headTall =
  (title: string, beside: string): Tall =>
  (times) => {
    const room = phoneRoom() - CLOSE
    const isUnder = (wordsWidth(title, 16) + wordsWidth(beside, 12)) * times + APART + 10 > room
    return Math.max(
      CLOSE - 18,
      linesIn(room - APART, title, 16, times, 1) * 22 * times +
        (isUnder && beside ? 10 + linesIn(room, beside, 12, times, 1) * 16 * times : 0),
    )
  }
/** Two buttons: one under the other when they are too wide together. */
const pairTall =
  (first: string, second: string): Tall =>
  (times) =>
    buttonWidth(first, times) + APART + 10 + buttonWidth(second, times, { icon: true }) > phoneRoom() ? 98 : 44
const unsentTall = (desk: Desk): Tall => {
  const [n, waits] = [desk.drafts().length, desk.aside().length]
  return (times) => (n ? 10 + 1 + 10 + 40 * times + 16 : 0) + (waits ? 10 + 16 + (20 + 2 * 16) * times + 2 : 0)
}

export function PhonePanel(props: { desk: Desk; onCopy: () => void }) {
  const { desk } = props
  return (
    <Choose>
      <Match when={desk.playing()}>
        <Under>
          <Row gap={10}>
            <Text role="strong" weight={1} maxLines={1}>
              {desk.board(desk.playing())?.name ?? ''}
            </Text>
            <Button testTag="stop-playing" icon="square" onPress={desk.stopPlaying}>
              Stop
            </Button>
          </Row>
        </Under>
      </Match>
      <Match when={desk.writing()}>
        <PhoneWrite desk={desk} />
      </Match>
      <Match when={desk.aiming()}>
        <PhoneAim desk={desk} />
      </Match>
      <Match when={desk.stage() === 'past'}>
        <Under
          closes
          top={() => (
            <PhoneHead
              desk={desk}
              title={pastTitle(desk)}
              beside={desk.pastError() || (desk.roundOf(desk.past())?.title ?? '')}
              bad={!!desk.pastError()}
            />
          )}
        >
          <Button testTag="now" kind="primary" alignSelf="stretch" onPress={() => desk.seePast(null)}>
            Back to now
          </Button>
        </Under>
      </Match>
      <Match when={desk.stage() === 'sent' && desk.underWay()}>
        {(open: Accessor<OpenRound>) => <PhoneSent desk={desk} open={open()} />}
      </Match>
      <Match when={desk.stage() === 'done'}>
        <PhoneDone desk={desk} />
      </Match>
      <Match when={desk.stage() === 'draft'}>
        <PhoneLook desk={desk} onCopy={props.onCopy} />
      </Match>
    </Choose>
  )
}

/** Words begun and left, under whatever there is. */
const Left = (props: { desk: Desk }) => <Waits of={props.desk} boards={props.desk.boards()} brief />

/** A note being written: over its field, what the agent asked, all of it. */
function PhoneWrite(props: { desk: Desk }) {
  const { desk } = props
  // Once for each question: the keyboard that opens makes the window another one.
  const place = createMemo(
    on(desk.asked, (question) =>
      question
        ? placeOf(askedTall(desk, phoneRoom()), (times) => MARGINS + fieldTall()(times) + unsentTall(desk)(times), {
            typing: true,
          })
        : undefined,
    ),
  )
  return (
    <Under
      words={desk.asked() ? () => <Asked desk={desk} /> : undefined}
      place={place()}
      of={desk.asked() ?? undefined}
    >
      <WriteNote desk={desk} compact />
      <Left desk={desk} />
    </Under>
  )
}

/** Notes on their way, over the button for others. */
function PhoneSent(props: { desk: Desk; open: OpenRound }) {
  const { desk } = props
  const many = () => props.open.notes.length > MOST_LINES
  const stuck = () => !!props.open.round.stuck || !desk.drawing()?.head.agent
  const place = createMemo(() =>
    placeOf(
      (times) => wayTall(props.open, phoneRoom(), stuck())(times) + notesTall(props.open.notes, { under: true })(times),
      (times) =>
        MARGINS +
        headTall(wayTitle(desk, props.open), wayCount(props.open))(times) +
        pairTall('Add a note', 'Send 12 notes')(times) +
        unsentTall(desk)(times),
      { cap: many() ? LINES : undefined },
    ),
  )
  return (
    <Under
      closes
      top={() => <PhoneHead desk={desk} title={wayTitle(desk, props.open)} beside={wayCount(props.open)} />}
      words={() => <UnderWay desk={desk} open={props.open} room={phoneRoom()} />}
      place={place()}
    >
      <Show
        when={desk.drafts().length}
        fallback={
          <Button testTag="add-note" icon="plus" alignSelf="stretch" onPress={desk.startNote}>
            Add a note
          </Button>
        }
      >
        <Pair
          first={
            <Button testTag="add-note" icon="plus" onPress={desk.startNote}>
              Add a note
            </Button>
          }
        >
          <SendButton desk={desk} room={phoneRoom()} />
        </Pair>
      </Show>
      <Left desk={desk} />
    </Under>
  )
}

/** What can be done with a screen, or with all of them. */
function PhoneLook(props: { desk: Desk; onCopy: () => void }) {
  const { desk } = props
  const picked = () => desk.picked()
  const play = () => {
    const of = picked() ?? desk.boards().find((b) => b.page && b.state === 'ready')
    if (of?.page) desk.play(of.id)
    else toast('It is a picture: there is nothing to play', 'info')
  }
  const ACTS: Tall = (times) => 44 + 16 * times + 4 + 10 + 1
  const question = () => desk.questions()[0]?.question
  const title = () => picked()?.name ?? 'All screens'
  const beside = () => {
    const of = picked()
    if (of?.trouble) return 'It can’t be shown. Write a note on it, and the agent sees to it'
    return of ? `${of.w} × ${of.h}` : ''
  }
  const place = createMemo(() =>
    placeOf(
      questionTall(askIn(question() ?? '', phoneRoom() - PIN, PHONE_LINES), PHONE_LINES),
      (times) => MARGINS + headTall(title(), beside())(times) + ACTS(times) + unsentTall(desk)(times),
    ),
  )
  return (
    <Under
      closes
      top={() => (
        <>
          <PhoneHead desk={desk} title={title()} beside={beside()} bad={!!picked()?.trouble} />
          <Row justify="spaceBetween" padding={[2, 24, question() ? 10 : 2, 24]}>
            <Act testTag="play" icon="circle-play" text="Play" onPress={play} />
            <Act testTag="note" icon="message-square-plus" text="Note" onPress={desk.startNote} />
            <Act
              testTag="copy-it"
              icon="copy"
              text="Copy"
              onPress={() => (picked() ? props.onCopy() : toast(`${pointing()} the screen you want first`, 'info'))}
            />
            <Act testTag="rounds" icon="history" text="Rounds" onPress={desk.openRounds} />
          </Row>
          <Show when={question()}>
            <Divider />
          </Show>
        </>
      )}
      words={
        question()
          ? () => (
              <Question
                notes={desk.questions()}
                round={desk.asking()}
                room={phoneRoom()}
                lines={PHONE_LINES}
                onOpen={() => desk.openRound(desk.asking() as number, desk.questions()[0]?.board ?? undefined)}
                onReply={desk.reply}
              />
            )
          : undefined
      }
      place={place()}
    >
      <Unsent desk={desk} />
      <Left desk={desk} />
    </Under>
  )
}

/** The notes that wait to be sent, with the way to them and the way out. */
function Unsent(props: { desk: Desk }) {
  const { desk } = props
  const n = () => desk.drafts().length
  return (
    <Show when={n()}>
      <Divider />
      <Row gap={12} padding={[4, 0, 0, 0]}>
        <Column weight={1}>
          <Text testTag="drafts" role="strong" onPress={desk.startNote}>
            {unsent(desk)}
          </Text>
          <Text role="small" tone="muted">
            {n() === 1 ? 'Send it, or add others to it' : 'They go together, as one round'}
          </Text>
        </Column>
        <Button
          testTag="send"
          kind="primary"
          icon="arrow-up"
          enabled={iii.env.online}
          loading={desk.sending()}
          onPress={() => void desk.sendAll()}
        >
          Send
        </Button>
      </Row>
    </Show>
  )
}

function Act(props: { testTag: string; icon: string; text: string; onPress: () => void }) {
  return (
    <Column align="center">
      <IconButton
        testTag={props.testTag}
        icon={props.icon}
        label={props.text}
        tone="default"
        size={44}
        onPress={props.onPress}
      />
      <Text role="small" onPress={props.onPress}>
        {props.text}
      </Text>
    </Column>
  )
}

function PhoneAim(props: { desk: Desk }) {
  const { desk } = props
  const n = () => desk.drafts().length
  const place = createMemo(() =>
    placeOf(
      notesTall(desk.drafts(), { under: true, off: true }),
      (times) => MARGINS + 2 * 22 * times + pairTall('Stop noting', 'Send 12 notes')(times),
      { cap: n() > MOST_LINES ? LINES : undefined },
    ),
  )
  return (
    <Under
      top={() => (
        <Row gap={10} testTag="aiming">
          <Text role="heading" weight={1}>
            {`${pointing()} the spot that should change`}
          </Text>
          <Text
            role="small"
            tone="muted"
            padding={[8, 0]}
            onPress={() => desk.write({ board: null, x: null, y: null })}
            testTag="whole"
          >
            All of it
          </Text>
        </Row>
      )}
      words={n() ? () => <Drafts of={desk} /> : undefined}
      place={place()}
    >
      <Show
        when={n()}
        fallback={
          <Button testTag="stop" alignSelf="stretch" onPress={desk.stopNoting}>
            Stop noting
          </Button>
        }
      >
        <Pair
          first={
            <Button testTag="stop" onPress={desk.stopNoting}>
              Stop noting
            </Button>
          }
        >
          <SendButton desk={desk} room={phoneRoom()} />
        </Pair>
      </Show>
      <Left desk={desk} />
    </Under>
  )
}

/** What came of the notes, one at a time, with its screen above; without notes, what the round was and did. */
function PhoneDone(props: { desk: Desk }) {
  const { desk } = props
  const round = () => desk.round.value()?.round ?? desk.roundOf(desk.answered())
  const many = () => desk.notes().length
  const isLast = () => desk.at() >= many() - 1
  const next = () => `Next, ${desk.at() + 2} of ${many()}`
  const titleOf = (r: Round | null | undefined) => (r ? roundTitle(r) : '')
  const which = (r: Round | null | undefined) =>
    [r?.title, many() > 1 ? `${desk.at() + 1} of ${many()}` : ''].filter(Boolean).join(' · ')
  const told = () => [aboutOf(round()), round()?.summary, desk.round.error()].filter(Boolean) as string[]
  const place = createMemo(() => {
    const note = desk.current()
    return placeOf(
      note ? noteTall(note) : (times) => told().reduce((h, words) => h + linesTall(phoneRoom(), words)(times) + 2, 0),
      (times) =>
        MARGINS +
        headTall(titleOf(round()), which(round()))(times) +
        pairTall(HOLD, isLast() ? GOOD : next())(times) +
        unsentTall(desk)(times),
    )
  })
  return (
    <Show
      when={round()}
      fallback={
        <Under>
          <Spinner alignSelf="center" />
        </Under>
      }
    >
      {(r: Accessor<Round>) => (
        <Under
          closes
          top={() => <PhoneHead desk={desk} title={roundTitle(r())} beside={which(r())} onBeside={desk.openRounds} />}
          words={
            desk.current() || told().length
              ? () => (
                  <Show
                    when={desk.current()}
                    fallback={
                      <Column gap={2}>
                        <Text tone="muted" visible={!!aboutOf(r())}>
                          {aboutOf(r()) ?? ''}
                        </Text>
                        <Text testTag="summary" visible={!!r().summary}>
                          {r().summary ?? ''}
                        </Text>
                        <Text tone="danger" visible={!!desk.round.error()}>
                          {desk.round.error()}
                        </Text>
                      </Column>
                    }
                  >
                    {(note: Accessor<Note>) => (
                      <NoteLine note={note()} under="none" onReply={() => desk.reply(note())} />
                    )}
                  </Show>
                )
              : undefined
          }
          place={place()}
          of={desk.current()?.id}
        >
          <Pair
            first={
              // Nothing was there before the first drawing: what one does with it is say what should change.
              <Show when={desk.canWatch()} fallback={<HoldButton desk={desk} round={r()} beside />}>
                <Button testTag="add-note" icon={roomyIcon('plus')} onPress={desk.startNote}>
                  Add a note
                </Button>
              </Show>
            }
          >
            <Show
              when={isLast()}
              fallback={
                <Button
                  testTag="next"
                  kind="primary"
                  a11yLabel={`Next, note ${desk.at() + 2} of ${many()}`}
                  onPress={() => desk.showNote(desk.at() + 1)}
                >
                  {next()}
                </Button>
              }
            >
              <GoodButton desk={desk} />
            </Show>
          </Pair>
          <Show when={desk.drafts().length}>
            <Divider />
            <UnsentLine desk={desk} />
          </Show>
          <Left desk={desk} />
        </Under>
      )}
    </Show>
  )
}
