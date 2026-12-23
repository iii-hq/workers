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
import { type Changed, list, type Note, obj, type Round, type RoundView, readRound, readUnreadable } from '../model/api'
import { fileFor, strip, thumb } from '../model/library'
import { momentText } from '../model/time'
import { aboutOf, listed, roundLine, why } from '../model/words'
import { Asks } from '../notes'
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
    return [...mine, ...older().filter((r) => !known.has(r.round))].filter((r) => r.status === 'done')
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
                {(n) => <LastRound id={id} round={n} />}
              </Show>
              <For each={all().slice(1, shown())}>
                {(earlier) => <Earlier id={id} round={earlier} now={r().round} open={!!drawing()?.drawing} />}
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

export const notesOf = (view: RoundView | null, board: string | undefined): readonly Note[] =>
  (view?.notes ?? []).filter((n) => n.board === board)

/** The note to speak of where there is room for one: the one that asks something goes first. */
export const told = (notes: readonly Note[]): Note | undefined => notes.find((n) => n.state === 'asked') ?? notes[0]

/** Opens the canvas at what the agent asked, with the answer begun. */
export const replyOn = (id: string, note: Note): void => {
  answer(id, note)
  open(id, note.board ? { board: note.board } : {})
}

/** How tall the two are at most: on a phone the whole of a screen is seen, wherever it changed. */
const TALL = { wide: 520, phone: 460 }

/** The last round: the line to drag over the first screen it changed, and the others to pick. */
function LastRound(props: { id: string; round: number }) {
  const view = useRound(props.id, () => props.round)
  const boards = createMemo(() => seenIn(view.value()))
  const [picked, setPicked] = createSignal<string | null>(null)
  const of = (board: string | null | undefined) => boards().find((b) => b.board === board)
  const one = () => of(picked()) ?? of(view.value()?.notes[0]?.board) ?? boards()[0]
  const note = () => told(notesOf(view.value(), one()?.board))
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
  const tall = () =>
    isWide() ? TALL.wide : Math.round(Math.min(TALL.phone, ((iii.env.width || 390) - 32) / (shape() ?? 0.5)))
  return (
    <Show when={view.value()} fallback={<Waiting what="this round" error={view.error()} retry={view.retry} />}>
      <Show
        when={one()}
        fallback={
          <Text testTag="no-change" tone="muted" padding={[20, 16]}>
            {view.value()?.dropped
              ? 'Its pictures were thrown away to save room.'
              : (view.value()?.round.summary ?? 'This round changed no screen.')}
          </Text>
        }
      >
        {(b: Accessor<Changed>) => (
          <Column gap={12} padding={16}>
            <Show when={b().board} keyed>
              {(_id) => (
                <Compare
                  testTag="compare"
                  label={`${b().title}, before and now`}
                  before={b().before ? fileFor(b().before?.files ?? [], 390) : undefined}
                  after={b().after ? fileFor(b().after?.files ?? [], 390) : undefined}
                  beforeLabel="Before"
                  afterLabel="Now"
                  mode={isWide() ? 'side' : 'wipe'}
                  height={tall()}
                  radius={12}
                  aspect={shape()}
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
                      <Card testTag={`picked-${each.board}`} padding={4} selected a11yLabel={each.title}>
                        <Shot picture={picture} radius={8} />
                      </Card>
                    </Show>
                  )
                }}
              </For>
            </Scroll>
            <Row gap={12} align="start">
              <Column weight={1} gap={4}>
                <Text testTag="picked" role="strong" maxLines={2}>
                  {b().title}
                </Text>
                <Text testTag="picked-line" role="small" tone="muted" maxLines={6} visible={said() !== ''}>
                  {said()}
                </Text>
              </Column>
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
    return strip(some.slice(0, 6), 89, 208, 6)
  })
  const words = () => {
    const notes = view.value()?.notes ?? []
    return aboutOf(props.round) ?? notes.map((note) => note.words).join(' ')
  }
  return (
    <Column testTag={`round-${n}`}>
      <Divider />
      <Column gap={8} padding={[14, 16]}>
        <Row gap={10} align="end">
          <Text role="heading" weight={1} maxLines={2}>
            {props.round.title}
          </Text>
          <Text role="small" tone="muted">
            {momentText(clock(), props.round.doneAt ?? props.round.createdAt, now())}
          </Text>
        </Row>
        <Text tone="secondary" maxLines={3} visible={words() !== ''}>
          {words()}
        </Text>
        <Row gap={6} align="end">
          <For each={pictures()}>{(picture) => <Shot picture={picture} radius={6} />}</For>
          <Column weight={1}>
            <Text role="small" tone="muted" visible={!pictures().length}>
              {view.value()?.dropped ? 'Its pictures were thrown away' : roundLine(props.round)}
            </Text>
          </Column>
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
