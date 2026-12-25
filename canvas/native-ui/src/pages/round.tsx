/** One round, screen by screen, before and after: side by side, with a line to drag, or as the two pages of an open fold. */

import {
  type Accessor,
  Button,
  Chip,
  Column,
  Compare,
  type CompareMode,
  type ComparePin,
  createMemo,
  createSignal,
  Divider,
  For,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  Page,
  Row,
  Scroll,
  Segmented,
  Show,
  StatusPanel,
  Text,
  usePage,
} from '@iii-dev/native-ui'
import { bringBack, open } from '../actions'
import { useDrawing, useRound } from '../drawing'
import {
  askIn,
  linesTall,
  noSide,
  phoneRoom,
  placeOf,
  plate,
  roomyIcon,
  say,
  sideRoom,
  sideTakes,
  sideWidth,
  takes,
} from '../fit'
import type { Changed, Note } from '../model/api'
import { questionsOf } from '../model/asked'
import { fileFor, thumb } from '../model/library'
import type { Size } from '../model/look'
import { count, roundTitle } from '../model/words'
import { Asks, notesTall } from '../notes'
import { toast } from '../store'
import { isWide, Notices, ROW, Shot, SideButton, Told, Under, Upto, Waiting } from '../ui'
import { APART, nameIn, notesOf, replyOn, Said, saidOf, told, useNear } from './rounds'

/** The screens it changed, beside the comparison. */

export function RoundPage(props: { params: JsonObject }) {
  const id = typeof props.params.id === 'string' ? props.params.id : ''
  const n = typeof props.params.round === 'number' ? props.params.round : 0
  const page = usePage()
  const { drawing } = useDrawing(id)
  const view = useRound(id, () => n)
  const [picked, setPicked] = createSignal(typeof props.params.board === 'string' ? props.params.board : null)
  const [mode, setMode] = createSignal<CompareMode>(isWide() ? 'side' : 'wipe')
  /** The screens that went back to how they were, from here. */
  const [undone, setUndone] = createSignal<ReadonlySet<string>>(new Set())
  const [busy, setBusy] = createSignal(false)
  const boards = () => view.value()?.boards ?? []
  const of = (board: string | null | undefined) => boards().find((b) => b.board === board)
  /** At first the screen that something is asked about. */
  const one = () => of(picked()) ?? of(view.value()?.notes.find((note) => note.state === 'asked')?.board) ?? boards()[0]
  const at = () => boards().findIndex((b) => b.board === one()?.board)
  const after = () => boards()[at() + 1]
  const notes = () => saidOf(view.value(), one()?.board)
  const placed = () => notesOf(view.value(), one()?.board)
  const nameOf = (b: Changed) => nameIn(drawing(), b)
  /** On a phone, over the buttons: what was said of this screen. */
  const place = createMemo(() =>
    placeOf(notesTall(notes()), (times) => 12 + 10 + 10 + 16 + 1 + 24 + 20 * times + 10 + 2 * 16 * times + 44, {
      cap: notes().length > 1 ? 150 : undefined,
    }),
  )
  const book = () => iii.env.posture === 'book' && !!iii.env.hinge
  const isNow = () => drawing()?.rounds[0]?.round === n
  /** With its panel put away: the question that waits, and the way to the other screens. */
  const asks = () => questionsOf(view.value()?.notes ?? [], drawing()?.drafts ?? [])[0]
  const hasLine = () => noSide() && (!!asks() || boards().length > 1)
  /** What each of the two has, about: the words and the buttons take the rest. */
  const room = createMemo((): Size => {
    const [w, h] = [iii.env.width || 390, iii.env.height || 844]
    if (book()) return { w: w / 2 - 48, h: h - 300 }
    if (!isWide()) return { w: w - 32, h: h - 340 }
    const all = w - sideTakes() - 64
    return { w: mode() === 'side' ? (all - APART.gap) / 2 : all, h: h - 140 - (hasLine() ? 8 : 0) }
  })
  const near = useNear(one, placed, room, () => 0.4)
  /** The names of the two: with the round where that has room, over the pictures or on them. */
  const named = (name: string, round: number) => {
    const all = [`${name}, round ${round}`, name]
    if (mode() === 'side') return all[0]
    return plate(Math.min(room().w, room().h * (near.shape() ?? 1)) / 2, all)
  }
  const files = createMemo(() => {
    const b = one()
    const width = isWide() ? 520 : 390
    return {
      before: b?.before ? fileFor(b.before.files, width) : undefined,
      after: b?.after ? fileFor(b.after.files, width) : undefined,
    }
  })
  const pins = createMemo(() =>
    placed().flatMap((note): ComparePin[] =>
      note.x === null || note.y === null ? [] : [{ x: note.x, y: note.y, n: note.n, state: 'draft', side: 'before' }],
    ),
  )
  /** Takes this screen back to before the round, or to what the round made of it. */
  const turn = async (b: Changed) => {
    if (busy()) return
    const back = !undone().has(b.board)
    setBusy(true)
    const made = await bringBack(id, back ? n - 1 : n, drawing()?.rounds[0]?.round ?? n, [b.board])
    setBusy(false)
    if (!made) return
    setUndone((all) => {
      const next = new Set(all)
      if (back) next.add(b.board)
      else next.delete(b.board)
      return next
    })
    toast(back ? `${nameOf(b)} is as it was. Nothing was lost` : `${nameOf(b)} is the new one again`)
  }
  /** The two buttons share a line of `room`: what is left when `beside` says all it can. */
  const turnWord = (b: Changed, room: number, icon: boolean, beside: string) => {
    if (!undone().has(b.board) && !b.after) return 'Bring it back'
    const words = undone().has(b.board) ? ['Use the new', 'Redo'] : ['Undo this', 'Undo']
    return say(room - 10 - takes(beside), words, { icon })
  }
  /** What is left for the one beside it. */
  const besideTurn = (b: Changed, room: number, icon: boolean, all: string[]) =>
    say(canTurn(b) ? room - 10 - takes(turnWord(b, room, icon, all[0]), { icon }) : room, all)
  const NOTE = ['Note on it', 'Note']
  const nextWords = () => (after() ? [`Next, ${nameOf(after() as Changed)}`, 'Next'] : ['Done'])
  /** The page of a book that says what is now. */
  const bookRoom = () => {
    const { at, size } = iii.env.hinge ?? { at: 0, size: 0 }
    return (iii.env.width || 779) - at - size - 44
  }
  /** The same on the page of a book that says what is now. */
  const nowPlace = createMemo(() => {
    const note = told(notes())
    const said = [note ? note.answer : view.value()?.round.summary, note?.question].filter(Boolean) as string[]
    return placeOf(
      (times) =>
        said.reduce((h, words) => h + linesTall(bookRoom(), words)(times) + 6, 0) + (note?.state === 'asked' ? 32 : 0),
      (times) => 8 + 22 * times + 8 + 20 + 8 + 14 + 44 + 16,
      { alone: true },
    )
  })
  const canTurn = (b: Changed) => b.before !== null && view.value()?.dropped !== true && b.what !== 'moved'
  const canNow = () => !drawing()?.drawing
  const noteOn = (b: Changed) => open(id, { board: b.board, note: true })
  const reply = (note: Note) => replyOn(id, note)
  const line = () =>
    [drawing()?.head.title, view.value() ? roundTitle(view.value()?.round as never).toLowerCase() : '']
      .filter(Boolean)
      .join(' · ')
  const compare = (b: Changed, more: { fold?: boolean; tall?: boolean; width?: number } = {}) => {
    const shape = b.after ?? b.before
    return (
      <Show when={b.board} keyed>
        {(_id) => (
          <Compare
            testTag="compare"
            weight={more.width ? 0 : 1}
            width={more.width}
            height={more.width ? -1 : undefined}
            label={`${nameOf(b)}, before and after round ${n}`}
            before={files().before}
            after={files().after}
            beforeLabel={more.fold ? undefined : named('Before', n - 1)}
            afterLabel={more.fold ? undefined : named(isNow() ? 'Now' : 'After', n)}
            mode={mode()}
            fold={more.fold ?? false}
            radius={more.tall ? 12 : 24}
            aspect={shape ? shape.w / shape.h : undefined}
            region={near.region()}
            pins={pins()}
          />
        )}
      </Show>
    )
  }
  /** Half of the line, for a question. */
  const askRoom = () => ((iii.env.width || 1200) - 64) / 2 - 24
  /** Side by side, the two stand near each other: as wide as they are at the height there is. */
  const across = (): number => {
    const all = (iii.env.width || 1200) - sideTakes() - 64
    if (mode() !== 'side') return all
    return Math.min(all, Math.round(2 * room().h * (near.shape() ?? 1)) + APART.gap)
  }
  const only = (b: Changed) =>
    b.what === 'new' ? 'It is new: there is nothing before it.' : b.what === 'gone' ? 'It was taken off.' : null
  const waiting = () => <Waiting what="this round" error={view.error()} retry={view.retry} />
  return (
    <Show
      when={book() && one()}
      fallback={
        <Page
          title={view.value()?.round.title ?? `Round ${n}`}
          subtitle={line()}
          actions={
            <Show when={isWide()}>
              <Row gap={8}>
                <near.Turn />
                <Segmented
                  testTag="mode"
                  options={['Side by side', 'Wipe']}
                  selected={mode() === 'side' ? 0 : 1}
                  onSelect={(i) => setMode(i === 0 ? 'side' : 'wipe')}
                />
                <SideButton what="the screens and the answers" visible={!!one()} />
              </Row>
            </Show>
          }
        >
          <Notices stale={view.value() ? view.error() : ''} disk={view.value()?.diskTrouble} retry={view.retry} />
          <Show when={view.value()} fallback={waiting()}>
            <Show when={view.value()?.dropped}>
              <StatusPanel
                testTag="dropped"
                variant="info"
                padding={[10, 16]}
                headline={view.value()?.cameWithout ? 'It came without its pictures' : 'Its pictures were thrown away'}
                detail={
                  view.value()?.cameWithout
                    ? 'Whoever sent this canvas sent only the words of this round.'
                    : 'The engine keeps the screens of old rounds for some time, to save room. The words stay.'
                }
              />
            </Show>
            <Show
              when={one()}
              fallback={
                <Scroll weight={1}>
                  <Column gap={8} padding={24} width={isWide() ? 560 : undefined}>
                    <Text testTag="no-change" tone="muted">
                      {view.value()?.round.summary ?? 'This round changed no screen.'}
                    </Text>
                    <Said notes={view.value()?.notes ?? []} onReply={reply} />
                  </Column>
                </Scroll>
              }
            >
              {(b: Accessor<Changed>) => (
                <Show
                  when={isWide()}
                  fallback={
                    <>
                      <Column weight={1} padding={16}>
                        {compare(b(), { tall: true })}
                      </Column>
                      <Under
                        top={() => (
                          <>
                            <Row gap={10}>
                              <Column weight={1}>
                                <Which boards={boards()} nameOf={nameOf} picked={b().board} onPick={setPicked} />
                              </Column>
                              <near.Turn />
                            </Row>
                            <Text role="small" tone="muted" visible={only(b()) !== null}>
                              {only(b()) ?? ''}
                            </Text>
                          </>
                        )}
                        words={notes().length ? () => <Said notes={notes()} onReply={reply} /> : undefined}
                        place={place()}
                        of={b().board}
                      >
                        <Row gap={10}>
                          <Button
                            testTag="turn"
                            icon="rotate-ccw"
                            weight={b().after ? 0 : 1}
                            visible={canTurn(b())}
                            enabled={canNow()}
                            loading={busy()}
                            onPress={() => void turn(b())}
                          >
                            {turnWord(b(), phoneRoom(), true, NOTE[0])}
                          </Button>
                          <Button
                            testTag="note"
                            kind="primary"
                            weight={1}
                            visible={b().after !== null}
                            a11yLabel={`Note on ${nameOf(b())}`}
                            onPress={() => noteOn(b())}
                          >
                            {besideTurn(b(), phoneRoom(), true, NOTE)}
                          </Button>
                        </Row>
                      </Under>
                    </>
                  }
                >
                  <Row weight={1} align="stretch">
                    <Column weight={1}>
                      {/* The line has the place of the free room around the two: they lose nothing for it. */}
                      <Row weight={1} padding={hasLine() ? [12, 32, 8, 32] : [28, 32]} justify="center" align="stretch">
                        {compare(b(), { width: across() })}
                      </Row>
                      <Show when={hasLine()}>
                        <Row gap={12} padding={[0, 32, 8, 32]}>
                          <Show when={asks()}>
                            {(note: Accessor<Note>) => (
                              <Told
                                asks
                                words={askIn(note().question ?? '', askRoom(), 1, 12)}
                                room={askRoom()}
                                onPress={() => setPicked(note().board)}
                              />
                            )}
                          </Show>
                          <Column weight={1}>
                            <Which boards={boards()} nameOf={nameOf} picked={b().board} onPick={setPicked} />
                          </Column>
                        </Row>
                      </Show>
                    </Column>
                    <Show when={!noSide()}>
                      <Divider vertical />
                      <Column width={sideWidth()}>
                        <Scroll testTag="boards" weight={1}>
                          <For each={boards()}>
                            {(each) => (
                              <BoardRow
                                board={each}
                                notes={notesOf(view.value(), each.board).length}
                                selected={each.board === b().board}
                                onPress={() => setPicked(each.board)}
                              />
                            )}
                          </For>
                          <Column padding={[14, 20]} gap={8}>
                            <Text role="small" tone="muted" visible={only(b()) !== null}>
                              {only(b()) ?? ''}
                            </Text>
                            <Said notes={notes()} numbered onReply={reply} />
                            <Text visible={!notes().length && !!view.value()?.round.about} tone="muted">
                              {view.value()?.round.about ?? ''}
                            </Text>
                          </Column>
                        </Scroll>
                        <Divider />
                        <Row gap={10} padding={[16, 20, 20, 20]}>
                          <Button
                            testTag="turn"
                            icon={roomyIcon('rotate-ccw')}
                            weight={b().after ? 0 : 1}
                            visible={canTurn(b())}
                            enabled={canNow() && !busy()}
                            // Where an icon has no room, nothing turns in its place either.
                            loading={busy() && !!roomyIcon('rotate-ccw')}
                            onPress={() => void turn(b())}
                          >
                            {turnWord(b(), sideRoom(), !!roomyIcon('rotate-ccw'), NOTE[0])}
                          </Button>
                          <Button
                            testTag="note"
                            kind="primary"
                            weight={1}
                            visible={b().after !== null}
                            a11yLabel={`Note on ${nameOf(b())}`}
                            onPress={() => noteOn(b())}
                          >
                            {besideTurn(b(), sideRoom(), !!roomyIcon('rotate-ccw'), NOTE)}
                          </Button>
                        </Row>
                      </Column>
                    </Show>
                  </Row>
                </Show>
              )}
            </Show>
          </Show>
        </Page>
      }
    >
      {(b: Accessor<Changed>) => (
        <Page topBar={false}>
          <Row padding={[8, 0]}>
            <Row width={iii.env.hinge?.at} padding={[0, 8]} gap={4}>
              <IconButton testTag="back" icon="chevron-left" label="Back" tone="default" onPress={() => page.pop()} />
              <Text role="heading">{b().before ? 'Before' : 'It wasn’t there'}</Text>
            </Row>
            <Text role="heading" weight={1} padding={[0, 16, 0, (iii.env.hinge?.size ?? 0) + 24]}>
              {b().after ? (isNow() ? 'Now' : `After round ${n}`) : 'It was taken off'}
            </Text>
            <near.Turn />
            <Column width={12} />
          </Row>
          <Column weight={1} padding={[8, 0, 20, 0]}>
            {compare(b(), { fold: true })}
          </Column>
          <Row align="end" padding={[8, 0, 16, 0]}>
            <Column width={iii.env.hinge?.at} gap={14} padding={[0, 20]}>
              <Text tone="muted" maxLines={4}>
                {told(notes())?.words ?? view.value()?.round.about ?? ''}
              </Text>
              <Which boards={boards()} nameOf={nameOf} picked={b().board} onPick={setPicked} />
            </Column>
            <Column weight={1} gap={14} padding={[0, 20, 0, (iii.env.hinge?.size ?? 0) + 24]}>
              <Upto height={nowPlace().height} of={told(notes())?.id}>
                <Column gap={6}>
                  <Text testTag="now-said">{told(notes())?.answer ?? view.value()?.round.summary ?? ''}</Text>
                  <Show when={told(notes())}>
                    {(note: Accessor<Note>) => <Asks note={note()} onReply={() => reply(note())} />}
                  </Show>
                </Column>
              </Upto>
              <Row gap={10}>
                <Button
                  testTag="turn"
                  icon="rotate-ccw"
                  visible={canTurn(b())}
                  enabled={canNow()}
                  loading={busy()}
                  onPress={() => void turn(b())}
                >
                  {turnWord(b(), bookRoom(), true, nextWords()[0])}
                </Button>
                <Button
                  testTag="next"
                  kind="primary"
                  weight={1}
                  a11yLabel={after() ? `Next, ${nameOf(after() as Changed)}` : undefined}
                  onPress={() => (after() ? setPicked(after()?.board ?? null) : page.pop())}
                >
                  {besideTurn(b(), bookRoom(), true, nextWords())}
                </Button>
              </Row>
            </Column>
          </Row>
        </Page>
      )}
    </Show>
  )
}

const Which = (props: {
  boards: readonly Changed[]
  nameOf: (b: Changed) => string
  picked: string
  onPick: (board: string) => void
}) => (
  <Show when={props.boards.length > 1}>
    <Scroll axis="horizontal" gap={8} testTag="which">
      <For each={props.boards}>
        {(b) => (
          <Chip
            testTag={`which-${b.board}`}
            text={props.nameOf(b)}
            selected={b.board === props.picked}
            onPress={() => props.onPick(b.board)}
          />
        )}
      </For>
    </Scroll>
  </Show>
)

function BoardRow(props: { board: Changed; notes: number; selected: boolean; onPress: () => void }) {
  const picture = () => {
    const side = props.board.after ?? props.board.before
    if (!side) return undefined
    const [w, h] = side.w > side.h ? [84, Math.round((84 * side.h) / side.w)] : [52, 84]
    return thumb({ id: props.board.board, title: props.board.title, ...side }, w, h)
  }
  return (
    <>
      <ListRow
        testTag={`board-${props.board.board}`}
        padding={ROW}
        title={props.board.title}
        subtitle={
          props.notes
            ? count(props.notes, 'note')
            : { new: 'New', gone: 'Taken off', moved: 'Moved', changed: 'Changed' }[props.board.what]
        }
        selected={props.selected}
        onPress={props.onPress}
        leading={
          <Show when={picture()}>
            {(p) => (
              <Column padding={[12, 0]}>
                <Shot picture={p()} radius={5} />
              </Column>
            )}
          </Show>
        }
      />
      <Divider />
    </>
  )
}
