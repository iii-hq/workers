/**
 * The board by state: a lane per column, one List of cards each, all in one
 * drag group. The host arranges the lanes: one per page under tabs on a
 * phone, where what waits for the person has the first tab; side by side on
 * a wide screen, where the columns that aren't the work (a backlog, what was
 * canceled) stand aside in a strip until they are asked for.
 */

import {
  type Bound,
  Button,
  Card,
  Column,
  createEffect,
  createList,
  createMemo,
  createRoot,
  EmptyState,
  For,
  Icon,
  Lanes,
  List,
  type NodeRef,
  onCleanup,
  Row,
  Show,
  Spinner,
  StatusDot,
  Text,
} from '@iii-dev/native-ui'
import { answerCard, newTicket, openTicket, ticketMenu } from '../actions'
import type { Column as BoardColumn } from '../api'
import { allRows, dropIndex, partial } from '../board'
import { FOR_YOU, lane, setLane, toggleFold, unfolded } from '../choices'
import { forYou, passing, rowBase, rowContext, scene } from '../derived'
import { createFeeder } from '../feed'
import { count } from '../format'
import { createRowCache, type TicketRow } from '../rows'
import { asideOf, isOpen } from '../stages'
import {
  complete,
  lanes,
  load,
  loaded,
  meta,
  more,
  moveTicket,
  narrowed,
  OFFLINE,
  online,
  paging,
  readingAll,
  scope,
  toast,
} from '../state'
import { Ago, EDGE, Face, isWide, Priority, Swatch, usePull } from '../ui'

/** The narrowest a column is drawn: four of them fill a laptop's window. */
const LANE = 260

const sameColumns = (a: readonly BoardColumn[], b: readonly BoardColumn[]) =>
  a.length === b.length && a.every((c, i) => c.id === b[i]?.id && c.label === b[i]?.label)

const asides = createRoot(() =>
  createMemo(() => {
    const m = meta()
    return new Set(m ? asideOf({ columns: m.columns, done: m.done, canceled: m.canceled }) : [])
  }),
)

/** The lanes in the order they are drawn: on a phone what waits first, and what stands aside last. */
const laneColumns = createRoot(() =>
  createMemo(
    (): BoardColumn[] => {
      const all = scene().columns
      if (isWide()) return all.filter((c) => !asides().has(c.id) || unfolded().includes(c.id))
      const tabs = [...all.filter((c) => !asides().has(c.id)), ...all.filter((c) => asides().has(c.id))]
      return forYou().length ? [{ id: FOR_YOU, label: 'For you' }, ...tabs] : tabs
    },
    [],
    { equals: sameColumns },
  ),
)

/** The column a phone shows: the one the person was in, or the first. Null while it shows what waits. */
export const columnOnScreen = (): string | null => {
  const id = (laneColumns().find((c) => c.id === lane()) ?? laneColumns()[0])?.id
  return !id || id === FOR_YOU ? null : id
}

export function Board() {
  // An empty one is no news; one brought back stays in the strip to be put aside again.
  const aside = createMemo(
    () =>
      scene().columns.filter(
        (c) => asides().has(c.id) && (unfolded().includes(c.id) || !!passing().get(c.id)?.length || partialLane(c.id)),
      ),
    undefined,
    { equals: sameColumns },
  )

  return (
    <Column weight={1}>
      <Show when={isWide() && forYou().length > 0}>
        <Row gap={8} padding={[10, EDGE, 0, EDGE]} testTag="for-you">
          <Icon name="hand" size={16} tone="attention" />
          <Text role="strong" tone="attention">{`${forYou().length} for you`}</Text>
          <Button
            testTag="go-through"
            small
            kind="ghost"
            trailingIcon="arrow-right"
            onPress={() => {
              const [first] = forYou()
              if (first) void openTicket(first.key)
            }}
          >
            Go through
          </Button>
        </Row>
      </Show>
      <Row weight={1} align="stretch">
        <Show when={isWide() && aside().length > 0}>
          <Aside columns={aside()} />
        </Show>
        <Columns columns={laneColumns()} />
      </Row>
    </Column>
  )
}

/** The columns that stand aside: how many each has; a touch brings it back between the others. */
function Aside(props: { columns: readonly BoardColumn[] }) {
  return (
    <Column gap={8} width={78} padding={[10, 0, 0, 10]}>
      <For each={props.columns}>
        {(c) => {
          const out = () => unfolded().includes(c.id)
          return (
            <Card
              testTag={`aside:${c.id}`}
              padding={[10, 2]}
              gap={2}
              selected={out()}
              a11yLabel={`${c.label}, ${shownOf(c.id)}. ${out() ? 'Put it aside' : 'Show the column'}`}
              onPress={() => toggleFold(c.id)}
            >
              <Text role="strong" align="center">
                {shownOf(c.id)}
              </Text>
              <Text role="small" tone="muted" align="center" maxLines={2}>
                {c.label}
              </Text>
            </Card>
          )
        }}
      </For>
    </Column>
  )
}

const laneOf = (id: string) => lanes().find((l) => l.id === id)
const partialLane = (id: string) => {
  const l = laneOf(id)
  return !!l && partial(l)
}

/** How many a column has: of those on screen, when a project or a filter narrows it. */
function shownOf(id: string): string {
  if (id === FOR_YOU) return String(forYou().length)
  const l = laneOf(id)
  if (!l) return ''
  const shown = passing().get(id)?.length ?? 0
  return complete() && (narrowed() || scope() !== null) ? count(shown) : count(l.total)
}

function Columns(props: { columns: readonly BoardColumn[] }) {
  const sources = new Map<string, ReturnType<typeof createList<TicketRow>>>()
  const sourceOf = (id: string) => {
    let source = sources.get(id)
    if (!source) {
      source = createList<TicketRow>({ key: 'key', kind: 'kind' })
      sources.set(id, source)
    }
    return source
  }
  /** List node → its lane: the source of a drop. */
  const listLane = new Map<NodeRef, string>()

  const index = () => {
    const at = props.columns.findIndex((c) => c.id === lane())
    return at < 0 ? 0 : at
  }

  const rowOf = createRowCache()
  const feed = createFeeder()
  // The cards of each lane follow the lanes, the filters and what a card looks up; only what changed travels.
  createEffect(() => {
    const base = rowBase()
    const ctx = rowContext()
    const shown = passing()
    for (const c of props.columns) {
      const rows = c.id === FOR_YOU ? forYou() : (shown.get(c.id) ?? [])
      feed(
        sourceOf(c.id),
        rows.map((t) => t.id),
        (i) => rowOf(rows[i], ctx, base),
      )
    }
    // Rows of tickets no lane holds any more are forgotten.
    rowOf.prune(new Set(lanes().flatMap((l) => l.rows.map((t) => t.id))))
  })

  const drop = (to: string) => (key: string | number, at: number, source: NodeRef | null) => {
    const id = String(key)
    const target = laneOf(to)
    const from = source ? listLane.get(source) : undefined
    const row = target && allRows(lanes()).find((r) => r.id === id)
    if (!target || !row || from === undefined) return
    if (!online()) return toast(OFFLINE, 'error')
    // The cards the lane shows, all of them: the host may hold only the first ones while a big lane is fed.
    const visible = (passing().get(to) ?? []).map((r) => r.id)
    const where = dropIndex(target.rows, visible, Number.isFinite(at) ? Math.max(0, Math.floor(at)) : 0, id)
    // Dropped where it already is: nothing to write.
    if (row.status === to && target.rows.findIndex((r) => r.id === id) === where) return
    void moveTicket(id, to, where)
  }

  const open = (item: TicketRow) => void openTicket(item.ticketKey)
  const menu = (item: TicketRow) => void ticketMenu(item)
  const pull = usePull(() => load(true))

  return (
    <Lanes
      testTag="lanes"
      weight={1}
      laneWidth={LANE}
      titles={props.columns.map((c) => c.label)}
      counts={props.columns.map((c) => shownOf(c.id))}
      selected={index()}
      onSelect={(i: number) => {
        const c = props.columns[i]
        if (c) setLane(c.id)
      }}
    >
      <For each={props.columns}>
        {(column) => {
          const mine = column.id === FOR_YOU
          // A lane that goes takes its list and source with it.
          let node: NodeRef | undefined
          onCleanup(() => {
            if (node) listLane.delete(node)
            sources.delete(column.id)
          })
          return (
            <List
              testTag={`lane:${column.id}`}
              ref={(list) => {
                node = list
                listLane.set(list, column.id)
              }}
              weight={1}
              source={sourceOf(column.id)}
              // What waits is in the order it was asked: nothing is dropped there, nor put higher.
              dragGroup={mine ? undefined : 'board'}
              gap={8}
              contentPadding={isWide() ? [6, 6, 16, 6] : [10, EDGE, 16, EDGE]}
              refreshing={pull.refreshing}
              onRefresh={pull.onRefresh}
              onEndReached={() => {
                if (complete() || readingAll() || mine) return
                void more(column.id)
              }}
              onDrop={mine ? undefined : drop(column.id)}
              templates={[
                (row) => <TicketCard row={row} onOpen={open} onMenu={menu} />,
                (row) => <AskCard row={row} onOpen={open} onMenu={menu} />,
              ]}
              empty={<EmptyLane column={column} />}
              footer={
                <Show when={!mine && !readingAll() && partialLane(column.id)}>
                  <Column gap={6} padding={12} align="center">
                    <Text role="small" tone="muted">
                      {`Showing ${laneOf(column.id)?.rows.length ?? 0} of ${laneOf(column.id)?.total ?? 0}`}
                    </Text>
                    <Button
                      small
                      testTag={`more:${column.id}`}
                      loading={paging().has(column.id)}
                      enabled={online()}
                      onPress={() => void more(column.id)}
                    >
                      Load more
                    </Button>
                  </Column>
                </Show>
              }
            />
          )
        }}
      </For>
    </Lanes>
  )
}

/** Nothing is open in any column, by their counts (a long column may not be read to its end). */
const allDone = () => {
  const { columns, stages } = scene()
  return columns.every((c) => !isOpen(stages.get(c.id)) || shownOf(c.id) === '0')
}

function EmptyLane(props: { column: BoardColumn }) {
  return (
    <Show when={loaded() && !readingAll()} fallback={<Spinner padding={24} />}>
      <Show
        when={!isWide()}
        fallback={
          <Text role="small" tone="faint" align="center" padding={[14, 12]}>
            {narrowed() ? 'None like that' : 'Nothing here'}
          </Text>
        }
      >
        <EmptyState
          icon="kanban"
          title={narrowed() ? `None like that in ${props.column.label}` : `Nothing in ${props.column.label}`}
          description={!narrowed() && allDone() ? 'Every ticket here is done.' : undefined}
          actions={
            <Show when={!narrowed()}>
              <Button small icon="plus" enabled={online()} onPress={() => void newTicket(props.column.id)}>
                New ticket
              </Button>
            </Show>
          }
        />
      </Show>
    </Show>
  )
}

interface CardProps {
  row: Bound<TicketRow>
  onOpen: (item: TicketRow) => void
  onMenu: (item: TicketRow) => void
}

/** The key, whose it is when the board shows several projects, what is above the rest, and who it is with. */
function CardFoot(props: { row: Bound<TicketRow> }) {
  const r = props.row
  return (
    <Row gap={8}>
      <Text role="idSmall" tone="muted" text={r.ticketKey} />
      <Row gap={5} weight={1}>
        <Swatch block={r.square} label="" size={8} visible={r.hasProject} />
        <Text role="small" tone="muted" maxLines={1} weight={1} text={r.project} visible={r.hasProject} />
      </Row>
      <StatusDot tone="ink" size={7} a11yLabel="Changed since you were here" visible={r.changed} />
      <Text role="small" tone="muted" text={r.subs} a11yLabel="Subtasks done" visible={r.hasSubs} />
      <Priority row={r} />
      <Face row={r} size={22} />
    </Row>
  )
}

function TicketCard(props: CardProps) {
  const r = props.row
  return (
    <Card selected={r.selected} gap={7} padding={12} onPress={props.onOpen} onLongPress={props.onMenu}>
      <Text role="strong" maxLines={3} tone={r.titleTone} text={r.title} />
      <Row gap={6} visible={r.hasLine}>
        <Icon name={r.lineIcon} size={13} tone="muted" />
        <Text role="small" tone="muted" maxLines={1} weight={1} text={r.line} />
      </Row>
      <CardFoot row={r} />
    </Card>
  )
}

/** A ticket whose agent waits: the question, and its answers where they fit. */
function AskCard(props: CardProps) {
  const r = props.row
  return (
    <Card tone="attention" gap={9} padding={12} onPress={props.onOpen} onLongPress={props.onMenu}>
      <Text role="strong" maxLines={3} text={r.title} />
      <Row gap={6}>
        <Icon name="hand" size={14} tone="attention" />
        <Text role="small" tone="attention" maxLines={3} weight={1} text={r.line} />
        <Ago at={r.at} visible={r.hasAt} />
      </Row>
      <Row gap={6}>
        <Button
          testTag="answer-0"
          small
          weight={1}
          text={r.a0}
          kind={r.k0}
          loading={r.l0}
          enabled={r.free}
          visible={r.hasA0}
          onPress={(item: TicketRow) => answerCard(item, 0)}
        />
        <Button
          testTag="answer-1"
          small
          weight={1}
          text={r.a1}
          kind={r.k1}
          loading={r.l1}
          enabled={r.free}
          visible={r.hasA1}
          onPress={(item: TicketRow) => answerCard(item, 1)}
        />
        <Button
          testTag="answer-2"
          small
          weight={1}
          text={r.a2}
          kind={r.k2}
          loading={r.l2}
          enabled={r.free}
          visible={r.hasA2}
          onPress={(item: TicketRow) => answerCard(item, 2)}
        />
        <Button testTag="answer" small kind="primary" visible={r.opens} onPress={props.onOpen}>
          Answer
        </Button>
      </Row>
      <CardFoot row={r} />
    </Card>
  )
}
