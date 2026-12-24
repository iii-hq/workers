/** The rounds of a canvas: the last one before and after, and the earlier ones, each with the way back to it. */

import {
  type Accessor,
  Button,
  Card,
  Column,
  Compare,
  type ComparePin,
  createEffect,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  iii,
  type JsonObject,
  Page,
  Row,
  Scroll,
  Show,
  StatusPanel,
  Text,
} from '@iii-dev/native-ui'
import { bringBackWithUndo, open } from '../actions'
import { useAnswer, useDrawing, useRound } from '../drawing'
import {
  type Changed,
  type Drawing,
  list,
  type Note,
  obj,
  type Round,
  type RoundView,
  readRound,
  readUnreadable,
} from '../model/api'
import { fileFor, strip, thumb } from '../model/library'
import { closeUp, type Size } from '../model/look'
import { momentText } from '../model/time'
import { aboutOf, isBlank, listed, pinState, roundLine, why } from '../model/words'
import { Asks, NoteLine, NoteLines } from '../notes'
import { answer } from '../pen'
import { clock, FN, now, read } from '../store'
import { isWide, Notices, Shot, Waiting } from '../ui'

/** Earlier rounds read at a time: each brings its pictures. */
const PAGE = 6

export function RoundsPage(props: { params: JsonObject }) {
  const id = typeof props.params.id === 'string' ? props.params.id : ''
  const { drawing, error, reload } = useDrawing(id)
  const [older, setOlder] = createSignal<readonly Round[]>([])
  const [more, setMore] = createSignal(false)
  const [shown, setShown] = createSignal(PAGE)
  const [moreError, setMoreError] = createSignal('')
  createEffect(() => setMore(drawing()?.moreRounds ?? false))
  const all = createMemo(() => {
    const mine = drawing()?.rounds ?? []
    const known = new Set(mine.map((r) => r.round))
    return [...mine, ...older().filter((r) => !known.has(r.round))].filter((r) => r.status === 'done' && !isBlank(r))
  })
  const last = () => all()[0]
  /** The ones whose files can't be read, which are in no list. */
  const lost = useAnswer(() => read(FN.rounds, { canvas_id: id, limit: 30 }).then(readUnreadable))
  const [olderLost, setOlderLost] = createSignal<readonly number[]>([])
  const unreadable = () => [...new Set([...(lost.value() ?? []), ...olderLost()])].sort((a, b) => a - b)
  const seeMore = async () => {
    const until = shown() + PAGE
    if (until > all().length && more()) {
      const oldest = Math.min(...all().map((r) => r.round))
      try {
        const answer = obj(await read(FN.rounds, { canvas_id: id, before: oldest, limit: 30 }))
        setOlder((had) => [...had, ...list(answer?.rounds).flatMap((r) => readRound(r) ?? [])])
        setOlderLost((had) => [...had, ...readUnreadable(answer)])
        setMore(answer?.more === true)
        setMoreError('')
      } catch (e) {
        return void setMoreError(why(e))
      }
    }
    setShown(until)
  }
  const under = () => {
    const r = last()
    const when = r?.doneAt ? momentText(clock(), r.doneAt, now()).replace('Today, ', 'today ') : ''
    return [drawing()?.head.title, [r && `round ${r.round}`, when].filter(Boolean).join(', ')]
      .filter(Boolean)
      .join(' · ')
  }
  return (
    <Page title="Rounds" subtitle={under()}>
      <Notices stale={drawing() ? error() : ''} disk={drawing()?.diskTrouble} retry={() => void reload()} />
      <StatusPanel
        testTag="unreadable"
        visible={unreadable().length > 0}
        variant="warn"
        padding={[10, 16]}
        headline={`${unreadable().length === 1 ? 'Round' : 'Rounds'} ${listed(unreadable())} can’t be read`}
        detail="The files are damaged. The other rounds and the canvas itself are as they were."
      />
      <Show when={drawing()} fallback={<Waiting what="the rounds" error={error()} retry={() => void reload()} />}>
        <Show
          when={last()}
          fallback={
            <EmptyState
              testTag="none"
              visible={!unreadable().length}
              icon="history"
              title="No round is done yet"
              description="Each time the agent draws, what was there before stays here, and it can come back."
            />
          }
        >
          {(r: Accessor<Round>) => (
            <Scroll testTag="rounds" weight={1}>
              <Show when={r().round} keyed>
                {(n) => <LastRound id={id} round={n} canvas={drawing()} />}
              </Show>
              <For each={all().slice(1, shown())}>
                {(earlier) => (
                  <Earlier
                    id={id}
                    round={earlier}
                    now={drawing()?.rounds[0]?.round ?? r().round}
                    open={!!drawing()?.drawing}
                  />
                )}
              </For>
              <Show when={moreError()}>
                <Text tone="danger" padding={[8, 16]}>
                  {moreError()}
                </Text>
              </Show>
              <Show when={more() || all().length > shown()}>
                <Button testTag="older" kind="ghost" alignSelf="center" onPress={() => void seeMore()}>
                  Older rounds
                </Button>
              </Show>
              <Column padding={12} />
            </Scroll>
          )}
        </Show>
      </Show>
    </Page>
  )
}

/** The screens a round changed that can be seen on both sides, else the ones there are now. */
const seenIn = (view: RoundView | null): readonly Changed[] => {
  const some = (view?.boards ?? []).filter((b) => b.after?.files.length || b.before?.files.length)
  const both = some.filter((b) => b.after && b.before && b.what !== 'moved')
  return both.length ? both : some
}

/** As the canvas calls it now; one that is gone from it, as its round did. */
export const nameIn = (canvas: Drawing | null, b: Changed): string =>
  canvas?.boards.find((now) => now.id === b.board)?.name ?? b.name

export const notesOf = (view: RoundView | null, board: string | undefined): readonly Note[] =>
  (view?.notes ?? []).filter((n) => n.board === board)

/** With the ones about the whole canvas, or about a screen that the round left as it was: these are said beside any. */
export const saidOf = (view: RoundView | null, board: string | undefined): readonly Note[] => [
  ...notesOf(view, board),
  ...(view?.notes ?? []).filter((n) => n.board !== board && !view?.boards.some((b) => b.board === n.board)),
]

/** Those notes, one under the other. A pin on the picture says nothing of how far its note is. */
export const Said = (props: { notes: readonly Note[]; numbered?: boolean; onReply: (note: Note) => void }) => (
  <NoteLines notes={props.notes}>
    {(note) => (
      <NoteLine
        note={props.numbered && pinState(note()) === 'done' ? { ...note(), state: 'draft' } : note()}
        under="none"
        onReply={() => props.onReply(note())}
      />
    )}
  </NoteLines>
)

/** The note to speak of where there is room for one: the one that asks something goes first. */
export const told = (notes: readonly Note[]): Note | undefined => notes.find((n) => n.state === 'asked') ?? notes[0]

/** Opens the canvas at what the agent asked, with the answer begun. */
export const replyOn = (id: string, note: Note): void => {
  answer(id, note)
  open(id, note.board ? { board: note.board } : {})
}

/** How tall the two are at most. */
const TALL = { wide: 520, phone: 460 }
/** The name over each of two that stand side by side, and what is between them. */
export const APART = { name: 26, gap: 48 }

/**
 * Before and now of a screen that would be small whole, under `least` of its
 * size: from near at first, at the place of its first note, until the person
 * wants all of it. `room` is what each of the two has.
 */
export function useNear(
  of: () => Changed | undefined,
  notes: () => readonly Note[],
  room: () => Size,
  least: () => number,
) {
  const [asked, setAsked] = createSignal<{ board: string; near: boolean } | null>(null)
  const side = () => of()?.after ?? of()?.before ?? null
  const place = () => {
    const on = notes().find((note) => note.x !== null && note.y !== null)
    return on ? { x: on.x ?? 0, y: on.y ?? 0 } : null
  }
  const small = () => {
    const [on, { w, h }] = [side(), room()]
    return !!on && Math.min(w / on.w, h / on.h) < least()
  }
  const near = () => {
    const mine = asked()
    return small() && (mine?.board === of()?.board ? mine?.near === true : place() !== null)
  }
  const region = () => (near() ? closeUp(side() as Size, place(), room()) : null)
  return {
    region,
    /** Width over height of what is seen of it. */
    shape: () => {
      const [on, part] = [side(), region()]
      return on ? (on.w / on.h) * (part ? part[2] / part[3] : 1) : undefined
    },
    Turn: () => (
      <Button
        testTag="near"
        small
        icon={near() ? 'minimize-2' : 'maximize-2'}
        visible={small()}
        onPress={() => setAsked({ board: of()?.board ?? '', near: !near() })}
      >
        {near() ? 'Whole screen' : 'Close up'}
      </Button>
    ),
  }
}

/** The last round: the line to drag over the first screen it changed, and the others to pick. */
function LastRound(props: { id: string; round: number; canvas: Drawing | null }) {
  const view = useRound(props.id, () => props.round)
  const boards = createMemo(() => seenIn(view.value()))
  const [picked, setPicked] = createSignal<string | null>(null)
  const of = (board: string | null | undefined) => boards().find((b) => b.board === board)
  /** At first the screen that something is asked about. */
  const one = () => of(picked()) ?? of(told(view.value()?.notes ?? [])?.board) ?? boards()[0]
  const note = () => told(saidOf(view.value(), one()?.board))
  const said = () => note()?.answer ?? note()?.words ?? view.value()?.round.summary ?? ''
  /** Where it changed: each on the side that is seen of it before the line is moved. */
  const pins = createMemo(() =>
    notesOf(view.value(), one()?.board).flatMap((of): ComparePin[] =>
      of.x === null || of.y === null
        ? []
        : [{ x: of.x, y: of.y, n: of.n, state: 'draft', side: !isWide() && of.x > 0.5 ? 'after' : 'before' }],
    ),
  )
  const shape = () => {
    const side = one()?.after ?? one()?.before
    return side?.w && side.h ? side.w / side.h : undefined
  }
  /** What each of the two has: as tall as a screen that is as wide as it, up to a limit. */
  const room = createMemo((): Size => {
    const page = (iii.env.width || 390) - 32
    const w = isWide() ? (page - APART.gap) / 2 : page
    return { w, h: Math.round(Math.min(isWide() ? TALL.wide : TALL.phone, w / (shape() ?? 0.5))) }
  })
  const near = useNear(
    one,
    () => notesOf(view.value(), one()?.board),
    room,
    () => (isWide() ? 0.4 : 0.6),
  )
  return (
    <Show when={view.value()} fallback={<Waiting what="this round" error={view.error()} retry={view.retry} />}>
      <Show
        when={one()}
        fallback={
          <Column gap={8} padding={[20, 16]}>
            <Text testTag="no-change" tone="muted">
              {view.value()?.cameWithout
                ? 'It came without its pictures.'
                : view.value()?.dropped
                  ? 'Its pictures were thrown away to save room.'
                  : (view.value()?.round.summary ?? 'This round changed no screen.')}
            </Text>
            <Said notes={view.value()?.notes ?? []} onReply={(note) => replyOn(props.id, note)} />
          </Column>
        }
      >
        {(b: Accessor<Changed>) => (
          <Column gap={12} padding={16}>
            <Show when={b().board} keyed>
              {(_id) => (
                <Compare
                  testTag="compare"
                  label={`${nameIn(props.canvas, b())}, before and now`}
                  before={b().before ? fileFor(b().before?.files ?? [], 390) : undefined}
                  after={b().after ? fileFor(b().after?.files ?? [], 390) : undefined}
                  beforeLabel="Before"
                  afterLabel="Now"
                  mode={isWide() ? 'side' : 'wipe'}
                  height={room().h + (isWide() ? APART.name : 0)}
                  radius={12}
                  aspect={shape()}
                  region={near.region()}
                  pins={pins()}
                />
              )}
            </Show>
            <Scroll axis="horizontal" gap={10}>
              <For each={boards()}>
                {(each) => {
                  const side = each.after ?? each.before
                  if (!side) return null
                  const picture = thumb({ id: each.board, title: each.title, ...side }, side.w > side.h ? 80 : 44, 64)
                  // Only the one that is looked at stands on a plate.
                  return (
                    <Show
                      when={each.board === b().board && boards().length > 1}
                      fallback={
                        <Column padding={5}>
                          <Shot
                            testTag={`pick-${each.board}`}
                            picture={picture}
                            radius={8}
                            onPress={() => setPicked(each.board)}
                          />
                        </Column>
                      }
                    >
                      <Card
                        testTag={`picked-${each.board}`}
                        padding={4}
                        selected
                        a11yLabel={nameIn(props.canvas, each)}
                      >
                        <Shot picture={picture} radius={8} />
                      </Card>
                    </Show>
                  )
                }}
              </For>
            </Scroll>
            <Column gap={4}>
              <Text testTag="picked" role="strong" maxLines={2}>
                {nameIn(props.canvas, b())}
              </Text>
              <Text testTag="picked-line" role="small" tone="muted" maxLines={6} visible={said() !== ''}>
                {said()}
              </Text>
            </Column>
            <Row gap={8} wrap>
              <near.Turn />
              <Button
                testTag="open-round"
                small
                onPress={() => void iii.nav.push('round', { id: props.id, round: props.round, board: b().board })}
              >
                Open the round
              </Button>
            </Row>
            <Show when={note()?.state === 'asked' && note()}>
              {(on: Accessor<Note>) => <Asks note={on()} onReply={() => replyOn(props.id, on())} />}
            </Show>
          </Column>
        )}
      </Show>
    </Show>
  )
}

/** What was there after an earlier round: what was asked, what it drew, and the way back to it. */
function Earlier(props: { id: string; round: Round; now: number; open: boolean }) {
  const n = props.round.round
  const view = useRound(props.id, () => n)
  const pictures = createMemo(() => {
    const some = (view.value()?.boards ?? []).flatMap((b) => {
      const side = b.after ?? b.before
      return side?.files.length ? [{ id: b.board, title: b.title, x: 0, y: 0, ...side }] : []
    })
    // The button is beside them on the narrowest phone too; with large letters it goes under them.
    return strip(some.slice(0, 6), 89, Math.min(208, (iii.env.width || 390) - 170), 6)
  })
  const words = () => {
    const notes = view.value()?.notes ?? []
    return aboutOf(props.round) ?? notes.map((note) => note.words).join(' · ')
  }
  return (
    <Column testTag={`round-${n}`}>
      <Divider />
      <Column gap={8} padding={[14, 16]}>
        {/* A long title has the line for itself, and the day goes under it. */}
        <Row gap={10} align="end" justify="spaceBetween" wrap>
          <Text role="heading" maxLines={2} padding={[0, 10, 0, 0]}>
            {props.round.title}
          </Text>
          <Text role="small" tone="muted">
            {momentText(clock(), props.round.doneAt ?? props.round.createdAt, now())}
          </Text>
        </Row>
        <Text tone="secondary" maxLines={3} visible={words() !== ''}>
          {words()}
        </Text>
        <Row gap={6} align="end" justify="spaceBetween" wrap>
          <Row gap={6} align="end" visible={pictures().length > 0}>
            <For each={pictures()}>{(picture) => <Shot picture={picture} radius={6} />}</For>
          </Row>
          <Text role="small" tone="muted" visible={!pictures().length}>
            {view.value()?.cameWithout
              ? 'It came without its pictures'
              : view.value()?.dropped
                ? 'Its pictures were thrown away'
                : roundLine(props.round)}
          </Text>
          <Button
            testTag={`bring-${n}`}
            icon="rotate-ccw"
            enabled={!props.open && view.value()?.dropped !== true}
            onPress={() =>
              void bringBackWithUndo(props.id, {
                round: n,
                now: props.now,
                said: (made) => `${props.round.title} is back, as round ${made.round}`,
              })
            }
          >
            Bring back
          </Button>
        </Row>
      </Column>
    </Column>
  )
}
