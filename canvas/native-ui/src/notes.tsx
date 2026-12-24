/** A note as a line: its number, its words, what the agent answered; and the place to write one. */

import {
  type Accessor,
  Blocks,
  Box,
  Button,
  Chip,
  Column,
  createEffect,
  createSignal,
  Divider,
  For,
  IconButton,
  iii,
  type JSX,
  ListRow,
  type NodeRef,
  on,
  Pin,
  Row,
  Scroll,
  Show,
  StatusPanel,
  Text,
  TextField,
  useContext,
} from '@iii-dev/native-ui'
import { openChat, tellAgain } from './actions'
import type { Desk } from './desk'
import { askIn, grows, linesIn, linesTall, phoneRoom, say, sideRoom, type Tall } from './fit'
import type { Agent, BoardView, Note, OpenRound } from './model/api'
import {
  agentName,
  beginnings,
  blocksLabel,
  count,
  noteTone,
  noteWhere,
  noteWord,
  openBlocks,
  openLine,
  pinState,
  stuckText,
} from './model/words'
import type { Notebook, Unfinished } from './pen'
import { clock, now, OnScreen } from './store'
import { Each, FLUSH, isAndroid, isTight, Keeps } from './ui'

/** What the agent asks back about a note and, while nobody answered, the way to answer. */
export const Asks = (props: { note: Note; onPress?: () => void; onReply?: () => void }) => (
  <Show when={props.note.question}>
    {(question: Accessor<string>) => (
      <>
        <Text
          testTag={`question-${props.note.id}`}
          role={props.note.state === 'asked' ? 'strong' : 'body'}
          onPress={props.onPress}
          selectable={!props.onPress}
        >
          {question()}
        </Text>
        <Show when={props.note.state === 'asked' && props.onReply}>
          <Button testTag={`reply-${props.note.id}`} small onPress={() => props.onReply?.()}>
            Answer it
          </Button>
        </Show>
      </>
    )}
  </Show>
)

/** A pin and what is between it and the words. */
export const PIN = 24 + 12

/** What waits for the person's answer: the first question, and how many there are more. */
export const Question = (props: {
  notes: readonly Note[]
  /** The round it was asked in. */
  round: number | null
  /** How wide it is, and how many lines the question has. */
  room: number
  lines: number
  /** To all that was said in that round. */
  onOpen?: () => void
  onReply: (note: Note) => void
}) => (
  <Show when={props.notes[0]}>
    {(note: Accessor<Note>) => (
      <Row gap={12} align="start" padding={[8, 0]} testTag="asks">
        {/* Its number is another round's: beside the notes for the next one, two would have the same. */}
        <Pin state={pinState(note())} hue="amber" />
        <Column weight={1} gap={6} padding={[2, 0, 0, 0]}>
          <Text
            testTag="asks-words"
            role="strong"
            maxLines={props.lines}
            a11yLabel={note().question ?? ''}
            onPress={props.onOpen}
          >
            {askIn(note().question ?? '', props.room - PIN, props.lines)}
          </Text>
          <Text testTag="asks-more" role="small" tone="muted" maxLines={2} onPress={props.onOpen}>
            {[`Asked in round ${props.round}`, props.notes.length > 1 ? count(props.notes.length - 1, 'other') : '']
              .filter(Boolean)
              .join(' · ')}
          </Text>
          <Button testTag="answer-it" small onPress={() => props.onReply(note())}>
            Answer it
          </Button>
        </Column>
      </Row>
    )}
  </Show>
)

/** Notes drawn before one asks for more of them, and in one turn of the script. */
const SHOWN = 60
const AT_ONCE = 15
/** The person's own words, before they end in "…". */
const NOTE_LINES = 12

/** How tall a note is on a phone. `under`: it has a line under its words; `off`: and the cross that takes it off. */
export const noteTall = (note: Note, { under = false, off = false } = {}): Tall => {
  const room = phoneRoom() - PIN - (off ? 28 + 12 : 0)
  const texts = [
    linesTall(room, note.words, NOTE_LINES),
    ...[note.answer, note.question].flatMap((words) => (words ? [linesTall(room, words)] : [])),
  ]
  const button = note.state === 'asked' ? 32 + 4 : 0
  return (times) =>
    texts.reduce((h, text) => h + text(times), (texts.length - 1) * 4) + (under ? 16 * times + 4 : 0) + button + 24
}
export const notesTall =
  (notes: readonly Note[], look?: { under?: boolean; off?: boolean }): Tall =>
  (times) =>
    notes.slice(0, SHOWN).reduce((h, note) => h + noteTall(note, look)(times) + 1, 0)

/** The same for the line that says what waits for an answer. */
export const questionTall =
  (words: string, lines: number): Tall =>
  (times) =>
    linesTall(phoneRoom() - PIN, words, lines)(times) + 2 * 16 * times + 32 + 2 * 6 + 18

export function NoteLine(props: {
  note: Note
  /** Under the words: where it points, or how far it is. */
  under: 'where' | 'state' | 'none'
  onPress?: () => void
  onRemove?: () => void
  /** It is being taken off. */
  leaving?: boolean
  onReply?: () => void
}) {
  // An answer says by itself that the note is done, unless it asks something too.
  const under = () =>
    props.under === 'state' && props.note.answer && props.note.state !== 'asked' ? 'none' : props.under
  return (
    <Row gap={12} align="start" padding={[11, 0]} testTag={`note-${props.note.id}`}>
      <Pin
        n={props.note.n || undefined}
        state={pinState(props.note)}
        hue={props.note.state === 'asked' ? 'amber' : 'none'}
      />
      <Column weight={1} gap={4} padding={[2, 0, 0, 0]}>
        <Text
          tone={props.note.answer || props.note.question ? 'muted' : 'default'}
          onPress={props.onPress}
          maxLines={NOTE_LINES}
        >
          {props.note.words}
        </Text>
        <Show when={props.note.answer}>
          {(words: Accessor<string>) => (
            <Text testTag={`answer-${props.note.id}`} onPress={props.onPress} selectable={!props.onPress}>
              {words()}
            </Text>
          )}
        </Show>
        <Show when={under() !== 'none'}>
          <Text role="small" tone={under() === 'state' ? noteTone(props.note) : 'muted'} maxLines={1}>
            {[under() === 'state' ? noteWord(props.note) : noteWhere(props.note), props.note.by]
              .filter(Boolean)
              .join(' · ')}
          </Text>
        </Show>
        <Asks note={props.note} onPress={props.onPress} onReply={props.onReply} />
      </Column>
      <IconButton
        testTag={`remove-${props.note.id}`}
        icon="x"
        size={28}
        label={`Take note ${props.note.n} off`}
        visible={!!props.onRemove}
        enabled={!props.leaving}
        onPress={() => props.onRemove?.()}
      />
    </Row>
  )
}

/** Notes one under the other, with a line between two. */
export function NoteLines(props: { notes: readonly Note[]; children: (note: Accessor<Note>) => JSX.Element }) {
  const [most, setMost] = createSignal(SHOWN)
  const more = () => props.notes.length - most()
  return (
    <Column>
      <Each each={props.notes.slice(0, most())} key={(note) => note.id} atOnce={AT_ONCE}>
        {(note) => (
          <>
            <Show when={note().id !== props.notes[0]?.id}>
              <Divider />
            </Show>
            {props.children(note)}
          </>
        )}
      </Each>
      <Show when={more() > 0}>
        <Divider />
        <ListRow
          testTag="more-notes"
          padding={FLUSH}
          icon="chevron-down"
          title={`${count(more(), 'more note')}`}
          onPress={() => setMost((n) => n + SHOWN)}
        />
      </Show>
    </Column>
  )
}

/** The notes not sent yet: a tap changes one, the cross takes it off. */
export const Drafts = (props: { of: Pick<Notebook, 'drafts' | 'change' | 'remove' | 'leaving'> }) => (
  <NoteLines notes={props.of.drafts()}>
    {(note) => (
      <NoteLine
        note={note()}
        under="where"
        onPress={() => props.of.change(note())}
        onRemove={() => void props.of.remove(note())}
        leaving={props.of.leaving(note().id)}
      />
    )}
  </NoteLines>
)

/** Of words begun and not added: where they are. */
export const unfinished = (boards: readonly BoardView[], { writing: { spot } }: Unfinished): string =>
  `Not finished, ${spot.board === null ? 'The whole canvas' : (boards.find((b) => b.id === spot.board)?.name ?? 'A screen')}`

/** Words begun and not added: each waits at its place, and a tap goes on with it. */
export function Waits(props: {
  of: Pick<Notebook, 'aside' | 'goOn'>
  boards: readonly BoardView[]
  /** Only the last one, with how many there are. */
  brief?: boolean
}) {
  const all = () => [...props.of.aside()].reverse()
  const others = () => (props.brief ? all().length - 1 : 0)
  return (
    <Each each={props.brief ? all().slice(0, 1) : all()} key={(one) => one.key} atOnce={AT_ONCE}>
      {(one) => (
        <Row gap={12} padding={[8, 0]} testTag="waits">
          <Pin state="draft" a11yLabel="Not finished" />
          <Column weight={1} gap={2}>
            <Text maxLines={props.brief ? 1 : 3} onPress={() => props.of.goOn(one())}>
              {one().words}
            </Text>
            <Text testTag="waits-where" role="small" tone="muted" maxLines={2}>
              {[unfinished(props.boards, one()), others() > 0 ? count(others(), 'other') : '']
                .filter(Boolean)
                .join(' · ')}
            </Text>
          </Column>
          <Button testTag="go-on" small onPress={() => props.of.goOn(one())}>
            Go on
          </Button>
        </Row>
      )}
    </Each>
  )
}

/** The desktop draws "Ctrl+Enter" beside the words of the one that adds; a phone only has it with a keyboard. */
const cancelWidth = () => (grows() ? 132 : 96)
const keysWidth = () => (grows() ? 36 : 74)

/** What is asked of the person where they write: the agent's question, or what should change; and on which screen. */
const askedOf = (desk: Desk): [asked: string, where: string] => [
  desk.asked() ?? 'What should change here?',
  desk.board(desk.writing()?.spot.board ?? null)?.name ?? 'The whole canvas',
]
export const Asked = (props: { desk: Desk }) => (
  <Column gap={2}>
    <Text testTag="asked" role="strong">
      {askedOf(props.desk)[0]}
    </Text>
    <Text role="small" tone="muted">
      {askedOf(props.desk)[1]}
    </Text>
  </Column>
)
/** How tall that is in a place that is so wide. */
export const askedTall = (desk: Desk, room: number): Tall => {
  const [asked, where] = askedOf(desk)
  return (times) => linesTall(room, asked)(times) + 2 + linesIn(room, where, 12, times) * 16 * times
}

/** What one writes with, where the keyboard leaves little: the field's lines, and whether the beginnings are there. */
export interface Low {
  lines: number
  begins: boolean
}
/** What is under the field, however large the letters are: beside a fold's canvas one button is under the other. */
const endsTall = (begins: boolean, stacked: boolean): number =>
  10 + (begins ? 32 + 10 : 0) + (stacked ? 2 * 44 + 8 : 44)
/** The field, what is over the buttons, and these. */
export const fieldTall =
  ({ lines, begins }: Low = { lines: 2, begins: false }, stacked = false): Tall =>
  (times) =>
    lines * 20 * times + 24 + endsTall(begins, stacked)

/**
 * What should change here, in the person's words; a few beginnings for who would rather tap. `compact`: under the
 * surface of a phone; `low`: beside a canvas, over the keyboard. In both what it is about stands above this, where it
 * can scroll. `line`: on a phone that lies down, all of it in one. `pad`: around it all; `over`: over a surface, so wide.
 */
export function WriteNote(props: {
  desk: Desk
  compact?: boolean
  low?: Low
  line?: boolean
  pad?: [number, number, number, number]
  over?: number
}) {
  const { desk } = props
  const shown = useContext(OnScreen)
  let field: NodeRef | undefined
  // The keyboard comes with a new field. For another place it is the same one, and the keyboard may be gone by then.
  createEffect(on(desk.spot, (at) => at && field && shown() && iii.ui.focus(field), { defer: true }))
  const other = () => desk.boards().find((b) => b.id !== desk.spot()?.board && b.state === 'ready')?.name ?? null
  const begin = (words: string) => {
    const now = desk.words().trim()
    desk.setWords(now ? `${now} ${words}` : words)
  }
  const isStacked = () => isTight() && !props.compact
  const saveWords = (): string[] => {
    const now = desk.writing()
    return now?.note ? ['Save note', 'Save'] : now?.replyTo ? ['Add answer', 'Add'] : ['Add note', 'Add']
  }
  /** Beside Cancel, and with the key the desktop draws in it. */
  const saveRoom = () =>
    (props.compact ? phoneRoom() : sideRoom()) - (isStacked() ? 0 : 10 + cancelWidth()) - keysWidth()
  const Save = (place: { weight?: number; alignSelf?: 'stretch' }) => (
    <Button
      testTag="add"
      kind="primary"
      weight={place.weight}
      alignSelf={place.alignSelf}
      keys="mod+enter"
      enabled={!!desk.words().trim() && iii.env.online}
      loading={desk.saving()}
      onPress={() => void desk.save()}
    >
      {props.line ? saveWords()[1] : say(saveRoom(), saveWords(), { icon: !grows() && desk.saving() })}
    </Button>
  )
  const Field = (is: { lines: number; hint: string; weight?: number }) => (
    <TextField
      ref={field}
      testTag="words"
      weight={is.weight}
      value={desk.words()}
      placeholder={is.hint}
      lines={is.lines}
      autofocus
      onChange={desk.setWords}
    />
  )
  if (props.line)
    return (
      <Row gap={6} testTag="writing">
        {/* No line is left to say what is asked: the field does, until one writes. */}
        <Field weight={1} lines={1} hint={askedOf(desk)[0]} />
        <IconButton testTag="cancel" icon="x" size={44} label="Cancel" onPress={desk.cancel} />
        <Save />
      </Row>
    )
  const begins = () => !desk.asked() && props.low?.begins !== false
  const Words = () => (
    <Field
      lines={props.low?.lines ?? (props.compact ? 2 : 3)}
      hint={desk.asked() ? 'Your answer' : 'What should change here?'}
    />
  )
  const Ends = () => (
    <>
      <Show when={begins()}>
        <Scroll axis="horizontal" gap={8} testTag="beginnings">
          <For each={beginnings(other())}>
            {(words) => <Chip testTag={`begin-${words}`} text={words} onPress={() => begin(words)} />}
          </For>
        </Scroll>
      </Show>
      <Show
        when={isStacked()}
        fallback={
          <Row gap={10}>
            <Button testTag="cancel" width={cancelWidth()} onPress={desk.cancel}>
              Cancel
            </Button>
            <Save weight={1} />
          </Row>
        }
      >
        <Column gap={8}>
          <Save alignSelf="stretch" />
          <Button testTag="cancel" alignSelf="stretch" onPress={desk.cancel}>
            Cancel
          </Button>
        </Column>
      </Show>
    </>
  )
  const pad = () => props.pad ?? [0, 0, 0, 0]
  return (
    <Show
      when={(props.compact || props.low) && isAndroid()}
      fallback={
        <Column gap={10} padding={props.pad} testTag="writing">
          <Show when={!props.compact && !props.low}>
            <Asked desk={desk} />
          </Show>
          <Words />
          <Ends />
        </Column>
      }
    >
      {/* The field grows with its words, and a Column gives its children their height in order: many words left the
          buttons none. Here theirs is around the field, which scrolls in what is left. */}
      <Box testTag="writing" contentAlign="bottomStart">
        <Keeps over={props.over}>
          <Column
            width={props.over ?? -1}
            padding={[pad()[0], pad()[1], pad()[2] + endsTall(begins(), isStacked()), pad()[3]]}
          >
            <Words />
          </Column>
        </Keeps>
        <Column width={-1} gap={10} padding={[0, pad()[1], pad()[2], pad()[3]]}>
          <Ends />
        </Column>
      </Box>
    </Show>
  )
}

/** How tall what stands over the notes on their way is. */
export const wayTall =
  ({ round, notes }: OpenRound, room: number, stuck: boolean): Tall =>
  (times) =>
    (round.steps.length ? 36 + 6 : 0) +
    // A panel with a title and two lines or three, and two buttons that may be one under the other.
    (stuck ? 28 + (2 * 20 + 3 * 18) * times + 2 * 32 + 8 + 10 + 2 * 6 : 0) +
    (round.about && !notes.length ? linesTall(room, round.about)(times) : 0) +
    // How many more are next.
    16 * times

export const stuckLine = (desk: Desk, { round }: OpenRound): string =>
  desk.drawing()?.head.agent ? openLine(round) : 'Nobody hears your notes'

/** Notes on their way: read or not, what is being drawn, and what to do when nobody answers. */
export function UnderWay(props: { desk: Desk; open: OpenRound; room: number }) {
  const { desk } = props
  const round = () => props.open.round
  const agent = () => desk.drawing()?.head.agent ?? null
  /** Telling it once more helps only when it isn't at something else. */
  const again = () => round().status === 'sent' && round().busySince === null
  const more = () => (desk.drawing()?.drawing ? (desk.drawing()?.waiting?.notes.length ?? 0) : 0)
  return (
    <Column gap={6} testTag="under-way">
      <Show when={round().steps.length}>
        <Blocks label={blocksLabel(round())} size="tile" height={36} items={openBlocks(round(), desk.boards())} />
      </Show>
      <Show when={round().stuck || !agent()}>
        <StatusPanel
          testTag="stuck"
          variant="warn"
          headline={stuckLine(desk, props.open)}
          detail={
            agent()
              ? stuckText(round(), agent() as Agent, clock(), now())
              : 'This canvas has no agent. Give it to one, and it reads them.'
          }
        />
        <Row gap={8} wrap padding={[2, 0, 8, 0]}>
          <Button
            testTag="tell-again"
            small
            onPress={() =>
              void (agent()
                ? again()
                  ? tellAgain(desk.id, round().round, agentName(agent()))
                  : openChat(agent()?.session as string)
                : iii.nav.push('agent', { id: desk.id }))
            }
          >
            {agent() ? (again() ? 'Tell it again' : 'Open the chat') : 'Choose an agent'}
          </Button>
          <Button
            testTag="hand"
            small
            visible={!!agent()}
            a11yLabel="Hand it to another chat"
            onPress={() => void iii.nav.push('agent', { id: desk.id })}
          >
            {say(props.room, ['Hand it to another chat', 'Hand it over'], { small: true })}
          </Button>
        </Row>
      </Show>
      <NoteLines notes={props.open.notes}>
        {(note) => (
          <NoteLine
            note={note()}
            under="state"
            onPress={() => desk.goTo([note().board ?? []].flat(), 40)}
            onReply={() => desk.reply(note())}
          />
        )}
      </NoteLines>
      <Show when={round().about && !props.open.notes.length}>
        <Text tone="muted">{round().about ?? ''}</Text>
      </Show>
      <Show when={more()}>
        <Text role="small" tone="muted" testTag="more-waiting">
          {`${count(more(), 'more note')} ${more() === 1 ? 'is' : 'are'} next.`}
        </Text>
      </Show>
    </Column>
  )
}
