/** Under the fold of a phone that stands on a table: the notes on the screen that plays above, and the other screens. */

import {
  Button,
  Card,
  Column,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  iii,
  Match,
  type NodeRef,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { Switch as Choose } from 'solid-js'
import { type OpenCanvas, useQuestions } from './drawing'
import { askIn, phoneRoom, say, takes } from './fit'
import type { BoardView, Note } from './model/api'
import { askingRound } from './model/asked'
import { playable } from './model/play'
import { count, roundWithTitle, sendWords } from './model/words'
import { Drafts, NoteLine, NoteLines, Question, Waits } from './notes'
import { answer, useNotebook } from './pen'
import { Each } from './ui'

/** With less than this the screens are a row over the notes. */
const TWO_SIDES = 600
/** The other screens, beside the notes: two in a line, with room for a word like "computer" in large letters. */
const SCREENS = 336

interface Given {
  id: string
  canvas: OpenCanvas
  /** The screen that plays. */
  board: string
  name: string
  onPlay: (board: string) => void
  onStop: () => void
}

export function Tabletop(props: Given) {
  const book = useNotebook(props.id, props.canvas.drawing, props.canvas.reload)
  const drawing = () => props.canvas.drawing()
  const [questions, question] = useQuestions(props.id, drawing, book.writing)
  const underWay = () => drawing()?.drawing ?? drawing()?.waiting ?? null
  const screens = createMemo(() => playable(drawing()?.boards ?? [], props.board))
  const beside = () => (iii.env.width || 882) >= TWO_SIDES
  const room = () => (beside() ? (iii.env.width || 882) - SCREENS - 49 : phoneRoom())
  /** The keyboard takes the most of this half: only what one writes with stays. */
  const [typing, setTyping] = createSignal(false)
  /** The note being written stays on the screen it began on. */
  const on = () => {
    const spot = book.writing()?.spot
    if (!spot || !book.words().trim()) return props.name
    return drawing()?.boards.find((b) => b.id === spot.board)?.name ?? 'the whole canvas'
  }
  const type = (words: string) => {
    const now = book.writing()
    if (!words.trim() && !now?.note) return book.close()
    if (!now || (!book.words().trim() && !now.note && !now.replyTo)) book.write(whole())
    book.setWords(words)
  }
  const whole = () => ({ board: props.board, x: null, y: null })
  let field: NodeRef | undefined
  /** What is begun with a tap has the keyboard with it. */
  const withKeys =
    <T,>(begin: (one: T) => void) =>
    (one: T) => {
      begin(one)
      if (field) iii.ui.focus(field)
    }
  /** The screen it was asked about plays above, if it can. */
  const reply = withKeys((note: Note) => {
    answer(props.id, note)
    if (note.board !== props.board && screens().some((b) => b.id === note.board)) props.onPlay(note.board as string)
  })
  const lists = { ...book, change: withKeys(book.change), goOn: withKeys(book.goOn) }
  /** Over the keyboard, in one small line: with the largest letters a fold has room for that, and a phone for none. */
  const asked = () => (typing() && beside() ? question() : null)
  // Words that wait for the screen above are in the field as soon as it is free.
  createEffect(() => {
    if (book.writing()) return
    const here = book
      .aside()
      .find(({ writing: { spot, note } }) => !note && spot.board === props.board && spot.x === null)
    if (here) book.goOn(here)
  })
  const title = () => {
    const open = underWay()
    if (open && !book.drafts().length) return roundWithTitle(drawing()?.head.agent ?? null, open)
    return book.drafts().length ? 'Notes for the next round' : 'Say what should change'
  }
  const sendRoom = (alone: boolean) => {
    const all = beside() ? SCREENS - 40 : phoneRoom()
    return alone ? all : all - 10 - takes('Stop', { icon: !beside() })
  }
  /** One under the other, or side by side: then without icons beside the keyboard of a fold. */
  const Actions = (given: { wide: boolean }) => (
    <>
      <Button
        testTag="stop"
        icon={given.wide || !beside() ? 'x' : undefined}
        weight={given.wide || book.drafts().length ? 0 : 1}
        alignSelf={given.wide ? 'stretch' : undefined}
        onPress={() => props.onStop()}
      >
        {given.wide ? 'Stop playing' : 'Stop'}
      </Button>
      <Button
        testTag="send"
        kind="primary"
        icon={given.wide || !beside() ? 'arrow-up' : undefined}
        weight={given.wide ? 0 : 1}
        alignSelf={given.wide ? 'stretch' : undefined}
        a11yLabel={`Send ${count(book.drafts().length, 'note')}`}
        visible={book.drafts().length > 0}
        enabled={iii.env.online && !book.sending()}
        // Beside the keyboard an icon has no room, nor what turns in its place.
        loading={book.sending() && (given.wide || !beside())}
        onPress={() => void book.sendAll()}
      >
        {say(sendRoom(given.wide), sendWords(book.drafts().length), {
          icon: given.wide || !beside(),
        })}
      </Button>
    </>
  )
  return (
    <Row weight={1} align="stretch" testTag="tabletop">
      <Column weight={1} padding={[typing() ? 0 : 8, beside() ? 24 : 16, typing() ? 8 : 20, beside() ? 24 : 16]}>
        <Show when={!beside() && !typing() && screens().length > 1}>
          <Scroll axis="horizontal" gap={8} testTag="screens">
            <Each each={screens()} key={(b) => b.id} atOnce={12}>
              {(b) => <Screen board={b()} on={b().id === props.board} onPlay={props.onPlay} />}
            </Each>
          </Scroll>
        </Show>
        <Show when={!typing()}>
          <Row gap={12} height={44}>
            <Text testTag="table-title" role="heading" weight={1} maxLines={1}>
              {title()}
            </Text>
            <Text role="small" tone="muted" visible={!!underWay() && !book.drafts().length && beside()}>
              You can fold it and go
            </Text>
          </Row>
        </Show>
        {/* Over the keyboard less than two lines are left: here and beside it one would see a part of the first. */}
        <Show
          when={!typing()}
          fallback={
            <Column weight={1} justify="end" padding={[0, 0, 2, 0]}>
              <Text testTag="asked" role="small" maxLines={1} visible={!!asked()}>
                {askIn(asked() ?? '', room(), 1, 12)}
              </Text>
            </Column>
          }
        >
          <Scroll testTag="table-notes" weight={1}>
            <Question notes={questions()} round={askingRound(drawing())} room={room()} lines={3} onReply={reply} />
            <Show when={questions().length && book.drafts().length}>
              <Divider />
            </Show>
            <Choose>
              <Match when={book.drafts().length}>
                <Drafts of={lists} />
              </Match>
              <Match when={underWay()?.notes.length}>
                <NoteLines notes={underWay()?.notes ?? []}>
                  {(note) => <NoteLine note={note()} under="state" onReply={() => reply(note())} />}
                </NoteLines>
              </Match>
              <Match when={!underWay()}>
                <Text tone="muted">Use the screen above, and write here what you would rather see.</Text>
              </Match>
            </Choose>
            <Waits of={lists} boards={drawing()?.boards ?? []} />
          </Scroll>
        </Show>
        <Row gap={10} padding={[typing() ? 0 : 12, 0, 0, 0]}>
          <TextField
            ref={field}
            testTag="words"
            weight={1}
            value={book.words()}
            placeholder={question() ? 'Your answer' : `Note on ${on()}`}
            hint={book.words().trim() && on() !== props.name && !asked() ? `On ${on()}` : undefined}
            imeAction="done"
            onChange={type}
            onFocus={setTyping}
            onSubmit={() => void book.save()}
          />
          <Button
            testTag="add"
            enabled={!!book.words().trim() && iii.env.online}
            loading={book.saving()}
            onPress={() => void book.save()}
          >
            {book.writing()?.note ? 'Save' : 'Add'}
          </Button>
        </Row>
        <Show when={!beside()}>
          <Row gap={10} padding={[10, 0, 0, 0]}>
            <Actions wide={false} />
          </Row>
        </Show>
      </Column>
      <Show when={beside()}>
        <Divider vertical />
        <Column width={SCREENS} gap={10} padding={typing() ? [8, 20] : [16, 20, 20, 20]}>
          <Text role="micro" tone="muted" visible={!typing()}>
            Screens
          </Text>
          <Show when={!typing()} fallback={<Column weight={1} />}>
            <Scroll weight={1} testTag="screens">
              <Column gap={8}>
                <Each each={pairs(screens())} key={([first]) => first.id} atOnce={8}>
                  {(pair) => (
                    <Row gap={8} align="start">
                      <Each each={pair()} key={(b) => b.id}>
                        {(b) => <Screen board={b()} on={b().id === props.board} onPlay={props.onPlay} grows />}
                      </Each>
                      <Show when={pair().length < 2}>
                        <Column weight={1} />
                      </Show>
                    </Row>
                  )}
                </Each>
              </Column>
            </Scroll>
          </Show>
          <Show when={typing()} fallback={<Actions wide />}>
            <Row gap={10}>
              <Actions wide={false} />
            </Row>
          </Show>
        </Column>
      </Show>
    </Row>
  )
}

const pairs = (all: readonly BoardView[]): BoardView[][] =>
  Array.from({ length: Math.ceil(all.length / 2) }, (_, i) => all.slice(i * 2, i * 2 + 2))

const Screen = (props: { board: BoardView; on: boolean; grows?: boolean; onPlay: (board: string) => void }) => (
  <Card
    testTag={`play-${props.board.id}`}
    weight={props.grows ? 1 : 0}
    padding={[12, 6]}
    selected={props.on}
    onPress={() => props.onPlay(props.board.id)}
  >
    <Text role="strong" align="center" width={props.grows ? -1 : undefined} maxLines={props.grows ? 2 : 1}>
      {props.board.name}
    </Text>
  </Card>
)
